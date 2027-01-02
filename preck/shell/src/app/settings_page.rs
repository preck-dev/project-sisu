// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The page of settings: opening it, its keyboard, and what a change in it does to the window.

use super::reveal::Reveal;
use super::*;
use crate::data_folder::Nothing;
use crate::settings::describe::{Kind as SettingsKind, Region};
use crate::settings::proxy;
use crate::sidebar::Stands;
use crate::{download_manager, search_engines};

impl App {
    /// Whether a tab shows the settings page and the keyboard is on the page.
    pub(super) fn settings_has_the_keyboard(&self) -> bool {
        self.settings.is_some() &&
            self.tabs.active().content == Content::Settings &&
            self.focus == Focus::Page
    }

    /// The facts the page states, and the line that says that nothing is blocked where the
    /// window has no blocker (rule EE10: the switch must not say what the browser does not do).
    pub(super) fn settings_facts(&self) -> crate::settings::page::Facts {
        let mut facts = self.loaded.borrow().facts();
        facts.contrast_theme =
            self.system.contrast.is_some() && self.variant() == look::Variant::HighContrast;
        facts.system_less_motion = self.less_motion;
        if self.options.lists.is_none() {
            facts
                .notices
                .push(strings::settings::BLOCKER_NOT_STARTED.to_owned());
        }
        // Why nothing is kept, in the place of the general sentence.
        if let Some(said) = self.options.keeps_nothing.as_ref().and_then(Nothing::said) {
            facts
                .notices
                .retain(|notice| notice != strings::settings::PROFILE_NONE);
            facts.notices.insert(0, said);
        }
        // Settings say of themselves that they are the same in every window (rule EL8).
        facts.private = self.kind.is_private();
        facts
    }

    /// The page of settings, opened at `at` (rule EL7).
    fn settings_page_at(&self, at: OpenAt) -> SettingsPage {
        SettingsPage::open(
            self.context.clone(),
            settings_window::keymap(),
            self.loaded.borrow().profile.clone(),
            self.settings_facts(),
            at,
        )
    }

    /// Another window of the profile, or an answer to a site, may have changed the settings
    /// since this window looked. It does what they say (rule WN2), and an open page of settings
    /// starts from what the profile holds now, so that it does not write the old ones back.
    pub(super) fn follow_profile(&mut self) -> Task<Message> {
        let loaded = self.loaded.borrow();
        if loaded.changes == self.settings_seen {
            return Task::none();
        }
        self.settings_seen = loaded.changes;
        let profile = loaded.profile.clone();
        drop(loaded);
        // The lists (answers to sites, sites without blocking) are shared as they are: only a
        // change of a setting is done again here.
        let mut applied = self.applied.clone();
        applied.lists = profile.lists.clone();
        let text_scale = self.text_scale;
        if applied != profile {
            self.apply_to_window(&profile);
        }
        if let Some(page) = self.settings.as_mut() {
            // First the lists, which the copies that "Undo" and an open question hold have too.
            let lists = page.take_window_lists(&profile.lists);
            if lists || page.profile != profile {
                page.profile = profile;
                page.revision += 1;
                self.refresh_settings();
            }
        }
        if self.text_scale == text_scale {
            Task::none()
        } else {
            self.fit_window()
        }
    }

    /// Shows the settings page in this tab (rule EL1).
    pub(super) fn show_settings(&mut self, at: OpenAt) {
        let page = self.settings_page_at(at);
        let tab = self.tabs.active_mut();
        tab.content = Content::Settings;
        tab.address = strings::settings::ADDRESS.to_string();
        tab.address_edited = false;
        tab.notice = None;
        self.settings = Some(page);
        self.refresh_settings();
    }

    /// The command "Settings": the page is shown, with the keyboard on it, and the part that
    /// scrolls shows where the keyboard is (issue #472, W6: the label "No place chosen" opens
    /// the page at the row for the place, which stands at the end of the page and was out of
    /// sight in a window of 800 pixels).
    pub(super) fn open_settings(&mut self, at: OpenAt) -> Task<Message> {
        self.site.close_panel();
        // There is one page of settings in a window: a tab that shows it is brought forward,
        // and the page is opened again where it was asked for.
        if let Some(place) = self.settings_tab() &&
            place != self.tabs.active_index()
        {
            if at != OpenAt::Menu {
                self.settings = Some(self.settings_page_at(at));
                self.refresh_settings();
            }
            return Task::batch([
                self.show_tab(place),
                self.set_focus(Focus::Page),
                self.scroll_settings_to_keyboard(),
            ]);
        }
        // "About" names a category, so it is opened there also in a tab that shows the page.
        if self.tabs.active().content != Content::Settings ||
            self.settings.is_none() ||
            at == OpenAt::About
        {
            self.show_settings(at);
        }
        Task::batch([
            self.set_focus(Focus::Page),
            self.scroll_settings_to_keyboard(),
        ])
    }

    /// "Licences and notices" under About: the page that `--licences` opens is opened in this
    /// tab. It is written to a folder of its own and loaded as a `file:` address, so nothing is
    /// fetched. If it cannot be written, the settings page stays and a line says so.
    pub(super) fn open_licences(&mut self) {
        if self.licences.is_none() {
            match licences::Shown::write() {
                Ok(shown) => self.licences = Some(shown),
                Err(error) => {
                    note!("preck-shell: the licences could not be written for the window: {error}");
                    self.tabs.active_mut().notice =
                        Some(strings::settings::LICENCES_NOT_OPENED.to_owned());
                    return;
                },
            }
        }
        let Some(url) = self.licences.as_ref().and_then(licences::Shown::url) else {
            self.tabs.active_mut().notice = Some(strings::settings::LICENCES_NOT_OPENED.to_owned());
            return;
        };
        self.tabs.active_mut().address = url.to_string();
        let _ = self.submit_address();
    }

    /// Makes the list of what the page shows again, after anything changed.
    pub(super) fn refresh_settings(&mut self) {
        // The page is kept while a tab shows it, whether or not that tab is shown.
        if self.settings_tab().is_none() {
            self.settings = None;
        }
        self.settings_items = self
            .settings
            .as_ref()
            .map(settings_describe::describe)
            .unwrap_or_default();
    }

    /// What the accessibility tree is given of the page.
    pub(super) fn settings_for_tree(&self) -> Option<access::SettingsTree> {
        let page = self
            .settings
            .as_ref()
            .filter(|_| self.tabs.active().content == Content::Settings)?;
        Some(access::SettingsTree {
            items: self.settings_items.clone(),
            keyboard: self
                .settings_items
                .iter()
                .position(|item| settings_describe::has_keyboard(page, item)),
        })
    }

    /// A click, or an assistive tool's press, on something of the page.
    pub(super) fn settings_act(&mut self, act: SettingsAct) -> Task<Message> {
        let Some(page) = self.settings.as_mut() else {
            return Task::none();
        };
        match act {
            SettingsAct::None => {},
            SettingsAct::Press(stop) => page.click(stop),
            SettingsAct::Category(cat) => page.show_category(cat),
            SettingsAct::Choose(id, value) => page.choose(id, &value),
            SettingsAct::InList(id, button) => page.click_list_button(id, button),
            SettingsAct::Town(at) => page.click_town(at),
        }
        let moved = self.set_focus(Focus::Page);
        Task::batch([moved, self.settings_changed()])
    }

    /// What an assistive tool asked of an item of the page: press it, or give it the keyboard.
    pub(super) fn settings_node_action(&mut self, request: &ActionRequest) -> Task<Message> {
        let Some(item) = access::settings_item_of(request.target_node)
            .and_then(|index| self.settings_items.get(index))
            .cloned()
        else {
            return Task::none();
        };
        note!("{}", node_action_line(request.action, &item));
        match request.action {
            AccessAction::Click if item.act != SettingsAct::None => self.settings_act(item.act),
            // Something happens only where that gives what was asked for.
            AccessAction::Expand | AccessAction::Collapse => {
                let wanted = request.action == AccessAction::Expand;
                match item.kind {
                    SettingsKind::Disclosure { open } if open != wanted => {
                        self.settings_act(item.act)
                    },
                    SettingsKind::Choice { open } if open != wanted && !item.disabled => {
                        if wanted {
                            return self.settings_act(item.act);
                        }
                        // A press on the open list would take the value that the arrows are
                        // on. Closing it changes no setting.
                        if let Some(page) = self.settings.as_mut() {
                            page.close_list();
                        }
                        self.settings_changed()
                    },
                    _ => Task::none(),
                }
            },
            AccessAction::Focus => {
                if let (Some(stop), Some(page)) = (item.stop, self.settings.as_mut()) {
                    page.focus_stop(stop);
                }
                let moved = self.set_focus(Focus::Page);
                Task::batch([moved, self.settings_changed()])
            },
            _ => Task::none(),
        }
    }

    /// A key of the page's own (section 10.1 of its specification).
    pub(super) fn settings_key(&mut self, key: SettingsKey) -> Task<Message> {
        let Some(page) = self.settings.as_mut() else {
            return Task::none();
        };
        // A space in the search field, in the field of "Add a site" or in the field of the place
        // is a space.
        let typing = page.focus == SettingsStop::Search ||
            page.adding.is_some() ||
            page.placing.is_some() ||
            matches!(page.focus, SettingsStop::Field(_));
        if key == SettingsKey::Space && typing {
            return self.settings_text(" ");
        }
        if key == SettingsKey::Enter && page.adding.is_some() {
            page.add_site();
        } else {
            page.press(key);
        }
        self.settings_changed()
    }

    pub(super) fn settings_input(&mut self, input: SettingsInput) -> Task<Message> {
        if self.bookmarks_has_the_keyboard() {
            return self.bookmarks_input(input);
        }
        if self.history_has_the_keyboard() {
            return self.history_input(input);
        }
        if self.downloads_search_has_the_keyboard() {
            return self.downloads_input(input);
        }
        if !self.settings_has_the_keyboard() {
            return Task::none();
        }
        match input {
            SettingsInput::Key(key) => self.settings_key(key),
            SettingsInput::Text(typed) => self.settings_text(&typed),
            SettingsInput::Backspace => {
                let Some(page) = self.settings.as_mut() else {
                    return Task::none();
                };
                if let SettingsStop::Field(field) = page.focus {
                    let mut text = page.server_text(field);
                    text.pop();
                    page.type_server(&text);
                } else if let Some(field) = &page.adding {
                    let mut text = field.text.clone();
                    text.pop();
                    page.type_site(&text);
                } else if let Some(field) = &page.placing {
                    let mut text = field.text.clone();
                    text.pop();
                    page.type_place(&text);
                } else if page.focus == SettingsStop::Search && !page.is_waiting_for_keys() {
                    let mut text = page.text.clone();
                    text.pop();
                    page.type_search(&text);
                }
                self.settings_changed()
            },
        }
    }

    /// Typing, into the field of "Add a site" if it is open, and otherwise into the search field
    /// when it has the keyboard (rule EF1).
    pub(super) fn settings_text(&mut self, typed: &str) -> Task<Message> {
        let Some(page) = self.settings.as_mut() else {
            return Task::none();
        };
        if page.is_waiting_for_keys() {
            return Task::none();
        }
        if let SettingsStop::Field(field) = page.focus {
            let text = format!("{}{typed}", page.server_text(field));
            page.type_server(&text);
        } else if let Some(field) = &page.adding {
            let text = format!("{}{typed}", field.text);
            page.type_site(&text);
        } else if let Some(field) = &page.placing {
            let text = format!("{}{typed}", field.text);
            page.type_place(&text);
        } else if page.focus == SettingsStop::Search && page.question.is_none() {
            let text = format!("{}{typed}", page.text);
            page.type_search(&text);
        }
        self.settings_changed()
    }

    /// What the page changed: the profile is written (rule EN3) and what the window does with
    /// each setting is done, at once (rule EE5); then the list of what is shown is made again.
    pub(super) fn settings_changed(&mut self) -> Task<Message> {
        let Some(page) = self.settings.as_mut() else {
            return Task::none();
        };
        // The buttons of the page that need the window: "Licences and notices" opens the page of
        // licences. The others ("Choose a folder", "Check now", "Make this the default
        // browser") are not on a page of this build (rule EE10).
        let pressed = page.take_pressed();
        let policy = page.policy.take();
        let profile = page.profile.clone();
        let text_scale = self.text_scale;
        if profile != self.loaded.borrow().profile {
            self.apply_profile(&profile);
            let facts = self.settings_facts();
            if let Some(page) = self.settings.as_mut() {
                page.facts = facts;
            }
        }
        // A larger text size needs a wider window.
        let fit = if self.text_scale == text_scale {
            Task::none()
        } else {
            self.fit_window()
        };
        if pressed.contains(&settings_window::LICENCES) {
            self.open_licences();
        }
        // "Open the folder" opens it in the system's file manager.
        if pressed.contains(&settings_window::DATA_FOLDER) &&
            let Some(folder) = &self.options.profile
        {
            download_manager::open(folder);
        }
        // "Clear browsing data" opens the form on the history page (rule CL1 of the history page).
        if pressed.contains(&settings_window::CLEAR_DATA) {
            return Task::batch([fit, self.open_clearing()]);
        }
        if let Some(policy) = policy.and_then(|address| url::Url::parse(address).ok()) {
            return Task::batch([fit, self.open_tab(Some(policy), true)]);
        }
        self.refresh_settings();
        Task::batch([fit, self.scroll_settings_to_keyboard()])
    }

    /// The part that scrolls shows the stop that has the keyboard (rule EO5). The row of the
    /// place, with the form that opens under it and the list of towns under the form, is
    /// brought into view whole (issue #472, W6).
    pub(super) fn scroll_settings_to_keyboard(&self) -> Task<Message> {
        let Some(page) = &self.settings else {
            return Task::none();
        };
        // An engine is measured where it is: the proportion below counts items, and the
        // engines are much taller than the lines under them (issue #2666).
        if let Some((first, last)) = settings_describe::engine_keyboard(&self.settings_items, page)
        {
            return self.reveal(
                Stands::Main,
                settings_view::item_id(first),
                settings_view::item_id(last),
            );
        }
        // Search has just been opened: the engine in use is in view, and so is the category
        // that has the keyboard, in its column. A narrow window scrolls as one, and shows the
        // category only.
        if !self.is_narrow() &&
            let Some(engine) = settings_describe::engine_in_use(&self.settings_items, page)
        {
            let category = settings_describe::drawn_keyboard(page, &self.settings_items)
                .map(|at| (Stands::Column, at));
            return Task::batch(std::iter::once((Stands::Main, engine)).chain(category).map(
                |(stands, at)| {
                    self.reveal(
                        stands,
                        settings_view::item_id(at),
                        settings_view::item_id(at),
                    )
                },
            ));
        }
        // A category or what stands under them is measured where it is, and so is anything in a
        // narrow window, where the whole page scrolls.
        if let Some(at) = settings_describe::drawn_keyboard(page, &self.settings_items) {
            let stands = match self.settings_items[at].region {
                Region::Top => Stands::Above,
                Region::Side => Stands::Column,
                Region::Main => Stands::Main,
            };
            if stands == Stands::Column || self.is_narrow() {
                let (first, last) = match settings_describe::place_group(&self.settings_items) {
                    Some(group) if page.keyboard_is_on_place() => group,
                    _ => (at, at),
                };
                return self.reveal(
                    stands,
                    settings_view::item_id(first),
                    settings_view::item_id(last),
                );
            }
        }
        let main: Vec<&SettingsItem> = self
            .settings_items
            .iter()
            .filter(|item| item.region == Region::Main)
            .collect();
        let at = main
            .iter()
            .position(|item| settings_describe::has_keyboard(page, item));
        let snapped = match at {
            Some(at) if main.len() > 1 => operation::snap_to(
                settings_view::MAIN_ID,
                iced::widget::scrollable::RelativeOffset {
                    x: 0.0,
                    y: at as f32 / (main.len() - 1) as f32,
                },
            ),
            _ => Task::none(),
        };
        // The proportion is only near: the row of the place, with its form and its towns, is
        // then measured and brought into view whole (issue #472, W6).
        match settings_describe::place_group(&self.settings_items) {
            Some((first, last)) if page.keyboard_is_on_place() => {
                snapped.chain(widget::operate(Reveal::new(
                    settings_view::item_id(first),
                    settings_view::item_id(last),
                    widget::Id::new(settings_view::MAIN_ID),
                )))
            },
            _ => snapped,
        }
    }

    /// Takes a new text size (`appearance.text_size`). Iced's scale factor is the text size, and
    /// it sends no `Resized` when only that changes, so the width of the window in logical pixels
    /// (which decides how many rows the toolbar has) is worked out again here: the same number of
    /// physical pixels, divided by the new scale.
    pub(super) fn rescale_window_width(&mut self, text_scale: f32) {
        self.window_width =
            crate::toolbar::width_after_rescale(self.window_width, self.text_scale, text_scale);
        self.window_height =
            crate::toolbar::width_after_rescale(self.window_height, self.text_scale, text_scale);
        self.text_scale = text_scale;
    }

    /// What was typed in a field of the proxy server is taken when the keyboard leaves the page,
    /// as it is when the keyboard goes to another stop of the page.
    pub(super) fn take_settings_draft(&mut self) {
        let Some(page) = self.settings.as_mut() else {
            return;
        };
        if page.draft.is_none() {
            return;
        }
        page.take_draft();
        let profile = page.profile.clone();
        if profile != self.loaded.borrow().profile {
            self.apply_profile(&profile);
        }
        self.refresh_settings();
    }

    /// Tells the engine what the settings say of the proxy, and the page of a failed load which
    /// words to use. The engine closes what is open when this changes (XP10).
    pub(super) fn apply_proxy(&mut self) {
        let loaded = self.loaded.borrow();
        let profile = &loaded.profile;
        let choice = profile.in_force(&self.context, proxy::CHOICE);
        self.notice.set_proxy(match choice.as_str() {
            proxy::SYSTEM => notice::ProxyChoice::System,
            proxy::UNCHOSEN => notice::ProxyChoice::Unreadable,
            _ => notice::ProxyChoice::Other,
        });
        if let Some(engine) = &self.engine {
            engine.set_proxy(&proxy::preferences(&self.context, profile));
        }
    }

    /// The switch of the site button changed the list of sites without blocking: the settings
    /// take it, so that their next change does not put the old list back.
    pub(super) fn keep_off_sites(&mut self) {
        let sites: Vec<String> = self.site.off_sites().iter().cloned().collect();
        {
            let mut loaded = self.loaded.borrow_mut();
            // This write does not go through `Loaded::keep`: it is counted here, so that the
            // page of settings of another window follows.
            loaded.changes += u64::from(loaded.profile.lists.off_sites != sites);
            loaded.profile.lists.off_sites = sites;
        }
        self.settings_follow();
    }

    /// An open page of settings shows the lists that the window changes itself.
    pub(super) fn settings_follow(&mut self) {
        if let Some(page) = self.settings.as_mut() &&
            page.take_window_lists(&self.loaded.borrow().profile.lists)
        {
            self.refresh_settings();
        }
    }

    /// Does what each setting says, with the window and the engine (rule EE5).
    pub(super) fn apply_profile(&mut self, profile: &crate::settings::profile::Profile) {
        let sites: std::collections::BTreeSet<String> =
            profile.lists.off_sites.iter().cloned().collect();
        if sites != *self.site.off_sites() {
            self.site.set_off_sites(sites);
        }
        settings_window::forget_early_ends(
            &self.loaded.borrow().profile,
            profile,
            &self.context,
            self.options.profile.as_deref(),
        );
        self.loaded.borrow_mut().keep(profile);
        self.downloads
            .borrow_mut()
            .set_ask(settings_window::asks_where_to_save(profile, &self.context));
        self.downloads.borrow_mut().set_folder(
            self.options
                .downloads_folder
                .clone()
                .or_else(|| settings_window::downloads_folder(profile, &self.context)),
        );
        self.blocked_days
            .borrow_mut()
            .switch(settings_window::counts_blocked(profile, &self.context));
        self.apply_to_window(profile);
    }

    /// The search engine that is chosen, which everything that searches asks for: Brave Search where
    /// the setting names none. It is read at each use, so that a new engine is used from the next
    /// search on, in every window.
    pub(crate) fn search_engine(&self) -> &'static search_engines::Engine {
        let loaded = self.loaded.borrow();
        search_engines::engine(&loaded.profile.in_force(&self.context, "search.engine"))
    }

    /// The part of [`App::apply_profile`] that each window does for itself.
    fn apply_to_window(&mut self, profile: &crate::settings::profile::Profile) {
        self.applied = profile.clone();
        self.apply_proxy();
        // The colours are the profile's, and change at once.
        self.restyle();
        self.apply_permission_settings();
        // The tabs of last time are kept only while the setting asks for them.
        if !settings_window::opens_last_tabs(profile, &self.context) {
            self.loaded.borrow().forget_tabs();
        } else {
            // Written again at the next change, now that the setting asks for them.
            self.remembered = SavedTabs::default();
        }
        let text_scale = settings_window::text_scale(profile, &self.context);
        self.rescale_window_width(text_scale);
        self.apply_history_setting();
        self.apply_blocking();
        self.apply_embedded();
        self.apply_popup_sites();
        self.apply_zoom();
        self.apply_less_motion();
        self.apply_source();
        self.apply_place();
        self.apply_size();
    }

    /// The setting `accessibility.motion_pages`: whether web pages are told that the person
    /// wants less motion.
    fn apply_less_motion(&mut self) {
        let on = settings_window::asks_less_motion(&self.loaded.borrow().profile, &self.context);
        if let Some(engine) = &self.engine {
            engine.set_less_motion(on);
        }
    }

    /// The setting `accessibility.zoom`, for web pages: the zoom that a page has when none was
    /// set for it (`app/zoom.rs`).
    pub(super) fn apply_zoom(&mut self) {
        self.set_default_zoom();
    }
}

/// What the window writes to its output when an assistive tool acts on an item of the page. A
/// name of an item can hold a site, a town or a folder, so it is told by its kind and its stop,
/// which are words of the program (issue #2029).
fn node_action_line(action: AccessAction, item: &SettingsItem) -> String {
    format!(
        "preck-shell: an assistive tool asked {action:?} of {:?} at {:?} on the settings page",
        item.kind, item.stop
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;
    use crate::settings::page::ServerField;
    use crate::window_kind::WindowKind;

    /// A window with two tabs on a profile folder: the first shows the settings, where a proxy
    /// server has been typed and not yet taken.
    fn typing_a_server(folder: &Path) -> App {
        let system = look::System {
            dark: false,
            contrast: appearance::contrast(),
        };
        let options = Options {
            profile: Some(folder.to_owned()),
            ..Options::default()
        };
        let (mut app, _) = App::without_engine(options, system);
        // A page of the web: showing it leaves the keyboard on the page.
        app.tabs.open(Tab {
            content: Content::Web,
            address: "https://example.org/".to_owned(),
            ..Tab::default()
        });
        let second = app.tabs.iter().nth(1).expect("a second tab").id;
        app.permissions.open_tab(second);
        let _ = app.open_settings(OpenAt::Proxy);
        let page = app.settings.as_mut().expect("the page of settings");
        page.choose(proxy::CHOICE, proxy::MANUAL);
        page.focus_stop(SettingsStop::Field(ServerField::Host));
        page.type_server("proxy.example");
        assert!(page.draft.is_some());
        assert!(!server_of(&app.loaded.borrow().profile).contains("proxy.example"));
        app
    }

    fn server_of(profile: &crate::settings::profile::Profile) -> String {
        profile.own.get(proxy::SERVER).cloned().unwrap_or_default()
    }

    fn server_on_disk(folder: &Path) -> String {
        let loaded = crate::settings::window::load(Some(folder), None, &BTreeSet::new());
        server_of(&loaded.profile)
    }

    #[test]
    fn the_line_of_an_assistive_tool_names_no_item_by_its_name() {
        let folder = tempfile::tempdir().expect("a folder");
        let app = typing_a_server(folder.path());
        let mut item = app.settings_items[0].clone();
        item.name = "Remove madeupword.example".to_owned();
        item.label = "madeupword".to_owned();
        item.value = "madeupword".to_owned();
        item.description = vec!["madeupword".to_owned()];
        let line = node_action_line(AccessAction::Click, &item);
        assert!(line.contains("Click"), "{line}");
        assert!(!line.contains("madeupword"), "{line}");
    }

    const SITE: &str = "https://example.org/";

    /// A window with a blocker on the profile in `folder`: the first tab is as it starts, the
    /// second shows a page of [`SITE`] and is in front.
    fn on_a_site(folder: &Path) -> App {
        let system = look::System {
            dark: false,
            contrast: appearance::contrast(),
        };
        let options = Options {
            profile: Some(folder.to_owned()),
            ..Options::default()
        };
        let (mut app, _) = App::without_engine(options, system);
        app.site.set_blocker(crate::switch::Blocker::On);
        app.tabs.open(Tab {
            content: Content::Web,
            address: SITE.to_owned(),
            page: crate::page::PageState {
                url: Some(SITE.to_owned()),
                ..Default::default()
            },
            ..Tab::default()
        });
        let second = app.tabs.iter().nth(1).expect("a second tab").id;
        app.permissions.open_tab(second);
        let _ = app.show_tab(1);
        app
    }

    fn page(app: &mut App) -> &mut SettingsPage {
        app.settings.as_mut().expect("the page of settings")
    }

    /// Issue #2666: the engine that is chosen is the one that the address field and its line
    /// search with, here and in a private window, from the next search on.
    #[test]
    fn the_chosen_engine_is_searched_with_everywhere() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        let (mut private, _) = app.another(WindowKind::Private);
        for (chosen, name, address) in [
            ("qwant", "Qwant", "https://www.qwant.com/?q=rust+book"),
            (
                "mojeek",
                "Mojeek",
                "https://www.mojeek.com/search?q=rust+book",
            ),
        ] {
            let _ = app.open_settings(OpenAt::Menu);
            page(&mut app).choose("search.engine", chosen);
            let _ = app.settings_changed();
            for window in [&mut app, &mut private] {
                let _ = window.open_tab(None, true);
                window.open_panel("rust book");
                let line = window.suggestions.as_ref().expect("a panel").enter_line();
                assert_eq!(
                    line.spoken(),
                    format!("Enter: search with {name} for “rust book”")
                );
                window.tabs.active_mut().address = "rust book".to_owned();
                let _ = window.submit_address();
                assert_eq!(window.tabs.active().address, address);
            }
        }
    }

    /// Issue #2689: when Search opens, the engine in use and the category that has the
    /// keyboard are both brought into view, each in its own part (rule EO5).
    #[test]
    fn search_opens_with_the_engine_in_use_and_the_category_in_view() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        let _ = app.open_settings(OpenAt::Menu);
        app.window_width = 1200.0;
        page(&mut app).show_category(crate::settings::tree::Cat::Search);
        app.refresh_settings();
        assert!(!app.is_narrow());
        let shown = app.settings.as_ref().expect("the page of settings");
        assert!(settings_describe::engine_in_use(&app.settings_items, shown).is_some());
        assert_eq!(app.scroll_settings_to_keyboard().units(), 2);
    }

    /// Expand and Collapse of an assistive tool do what they say to "Details", and nothing
    /// where it is so already.
    #[test]
    fn an_assistive_tool_expands_and_collapses_the_details_of_an_engine() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        let _ = app.open_settings(OpenAt::Menu);
        page(&mut app).show_category(crate::settings::tree::Cat::Search);
        app.refresh_settings();
        for (action, open) in [
            (AccessAction::Collapse, false),
            (AccessAction::Expand, true),
            (AccessAction::Expand, true),
            (AccessAction::Collapse, false),
        ] {
            let at = app
                .settings_items
                .iter()
                .position(|item| item.stop == Some(SettingsStop::Details("brave")))
                .expect("Details of Brave");
            // By the window's own way in, which lets only some actions through.
            let _ = app.access_action(ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node: access::settings_node(at),
                data: None,
            });
            assert_eq!(
                page(&mut app).details,
                open.then_some("brave"),
                "{action:?}"
            );
        }
    }

    /// An engine that the file names and this version does not know gives Brave Search, and the
    /// rest of the file still counts.
    #[test]
    fn an_unknown_engine_in_the_settings_file_gives_brave_search() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        let _ = app.open_settings(OpenAt::Menu);
        page(&mut app).choose("search.engine", "mojeek");
        page(&mut app).choose("appearance.theme", "dark");
        let _ = app.settings_changed();
        drop(app);
        let file = folder.path().join(crate::settings::store::SETTINGS_FILE);
        let text = std::fs::read_to_string(&file).expect("the settings");
        assert!(text.contains("\"mojeek\""), "{text}");
        std::fs::write(&file, text.replace("\"mojeek\"", "\"x\"")).expect("written");
        let app = on_a_site(folder.path());
        assert_eq!(app.search_engine().id, "brave");
        let loaded = app.loaded.borrow();
        assert_eq!(
            loaded.profile.in_force(&app.context, "search.engine"),
            "brave"
        );
        assert_eq!(
            loaded.profile.in_force(&app.context, "appearance.theme"),
            "dark"
        );
    }

    /// Issue #2711: a profile of 0.9.0, whose default was Qwant, holds no engine unless one
    /// was written into it. Without one it searches with Brave Search; with one it keeps it.
    #[test]
    fn a_profile_of_0_9_0_keeps_a_written_engine_and_otherwise_searches_with_brave_search() {
        for (values, engine) in [
            (r#""appearance.theme": "dark""#, "brave"),
            (r#""search.engine": "qwant""#, "qwant"),
        ] {
            let folder = tempfile::tempdir().expect("a folder");
            let file = folder.path().join(crate::settings::store::SETTINGS_FILE);
            let text = format!(
                r#"{{"form": 1, "mode": "user-friendly", "values": {{{values}}}, "keys": {{}},
                    "lists": {{}}, "made": {{"updates.automatic": false,
                    "blocking.update_lists": false, "older": false, "asked": false}}}}"#
            );
            std::fs::write(&file, text).expect("written");
            let app = on_a_site(folder.path());
            assert_eq!(app.search_engine().id, engine, "{values}");
        }
    }

    #[test]
    fn the_card_turned_on_again_forgets_the_early_ends() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        let _ = app.open_settings(OpenAt::OpenSettings);
        crate::card_mark::Mark::put(folder.path(), false, 2, "Intel 1.0");
        for (value, kept) in [("off", true), ("on", false)] {
            page(&mut app).choose("appearance.graphics_card", value);
            let _ = app.settings_changed();
            assert_eq!(
                crate::card_mark::read(folder.path()).is_some(),
                kept,
                "{value}"
            );
        }
    }

    fn change_another_setting(app: &mut App) {
        page(app).choose("appearance.theme", "dark");
        let _ = app.settings_changed();
        assert_eq!(app.loaded.borrow().profile.own["appearance.theme"], "dark");
    }

    /// The window, its settings page and a window started again all have `sites`.
    fn sites_are(mut app: App, folder: &Path, sites: &[&str]) {
        assert_eq!(app.loaded.borrow().profile.lists.off_sites, sites);
        assert_eq!(page(&mut app).profile.lists.off_sites, sites);
        assert!(app.site.off_sites().iter().eq(sites));
        drop(app);
        let again = on_a_site(folder);
        assert!(again.site.off_sites().iter().eq(sites));
        assert_eq!(again.loaded.borrow().profile.lists.off_sites, sites);
    }

    fn shown_in_the_list(app: &App) -> bool {
        format!("{:?}", app.settings_items).contains("example.org")
    }

    fn press_the_switch(app: &mut App) {
        let _ = app.panel_press(Control::Switch);
    }

    fn use_the_command(app: &mut App) {
        let _ = app.run(Command::ToggleBlocking);
    }

    #[test]
    fn a_switch_pressed_while_the_settings_are_open_stays_as_it_was_left() {
        for switch in [press_the_switch, use_the_command] {
            let folder = tempfile::tempdir().expect("a folder");
            let mut app = on_a_site(folder.path());
            let _ = app.show_tab(0);
            let _ = app.open_settings(OpenAt::OpenSettings);
            assert!(!shown_in_the_list(&app));
            // Off for the site.
            let _ = app.show_tab(1);
            switch(&mut app);
            assert!(shown_in_the_list(&app));
            let _ = app.show_tab(0);
            change_another_setting(&mut app);
            sites_are(app, folder.path(), &["example.org"]);

            // And on again, from the list that the start before left.
            let mut app = on_a_site(folder.path());
            let _ = app.show_tab(0);
            let _ = app.open_settings(OpenAt::OpenSettings);
            assert!(shown_in_the_list(&app));
            let _ = app.show_tab(1);
            switch(&mut app);
            assert!(!shown_in_the_list(&app));
            let _ = app.show_tab(0);
            change_another_setting(&mut app);
            sites_are(app, folder.path(), &[]);
        }
    }

    /// The switch is pressed in one window while the settings are open in another: a change
    /// made there does not put the old list back.
    #[test]
    fn a_switch_pressed_in_another_window_stays_as_it_was_left() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut a = on_a_site(folder.path());
        let system = look::System {
            dark: false,
            contrast: appearance::contrast(),
        };
        let mut b = App::window(a.program.clone(), Options::default(), system);
        let _ = b.open_settings(OpenAt::OpenSettings);
        assert!(!shown_in_the_list(&b));
        press_the_switch(&mut a);
        // What the next choice on the page starts with.
        let _ = b.update(Message::Gone(0));
        change_another_setting(&mut b);
        sites_are(b, folder.path(), &["example.org"]);
    }

    #[test]
    fn settings_opened_after_the_switch_have_its_list() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        press_the_switch(&mut app);
        let _ = app.show_tab(0);
        let _ = app.open_settings(OpenAt::OpenSettings);
        change_another_setting(&mut app);
        sites_are(app, folder.path(), &["example.org"]);
    }

    #[test]
    fn undo_of_put_all_back_does_not_turn_the_switch_back() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        let _ = app.show_tab(0);
        let _ = app.open_settings(OpenAt::Menu);
        change_another_setting(&mut app);
        page(&mut app).click(SettingsStop::PutAllBack);
        page(&mut app).click(SettingsStop::Yes);
        let _ = app.settings_changed();
        let _ = app.show_tab(1);
        press_the_switch(&mut app);
        let _ = app.show_tab(0);
        page(&mut app).click(SettingsStop::Undo);
        let _ = app.settings_changed();
        assert_eq!(app.loaded.borrow().profile.own["appearance.theme"], "dark");
        sites_are(app, folder.path(), &["example.org"]);
    }

    #[test]
    fn an_open_question_does_not_turn_the_switch_back() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        let _ = app.show_tab(0);
        let _ = app.open_settings(OpenAt::ChangeMode);
        page(&mut app).choose("protection.mode", "privacy-first");
        assert!(page(&mut app).question.is_some());
        let _ = app.show_tab(1);
        press_the_switch(&mut app);
        let _ = app.show_tab(0);
        page(&mut app).click(SettingsStop::Yes);
        let _ = app.settings_changed();
        assert_eq!(app.loaded.borrow().profile.mode.id(), "privacy-first");
        sites_are(app, folder.path(), &["example.org"]);
    }

    #[test]
    fn an_answer_removed_while_the_settings_are_open_stays_removed() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = on_a_site(folder.path());
        app.loaded
            .borrow_mut()
            .profile
            .lists
            .answers
            .push(crate::settings::profile::Answer {
                host: "example.org".to_owned(),
                what: crate::permission::Kind::Location.row().to_owned(),
                state: crate::permission::window::STATE_BLOCK.to_owned(),
                last_use: None,
                source: None,
            });
        app.apply_permission_settings();
        app.permissions_step(Vec::new());
        let _ = app.show_tab(0);
        let _ = app.open_settings(OpenAt::OpenSettings);
        assert_eq!(page(&mut app).profile.lists.answers.len(), 1);
        let _ = app.show_tab(1);
        app.permissions_step(Vec::new());
        let _ = app.panel_press(Control::Remove(crate::permission::Kind::Location));
        assert!(page(&mut app).profile.lists.answers.is_empty());
        let _ = app.show_tab(0);
        change_another_setting(&mut app);
        assert!(app.loaded.borrow().profile.lists.answers.is_empty());
        drop(app);
        assert!(
            on_a_site(folder.path())
                .loaded
                .borrow()
                .profile
                .lists
                .answers
                .is_empty()
        );
    }

    #[test]
    fn a_typed_server_is_taken_when_another_tab_is_shown() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = typing_a_server(folder.path());
        let _ = app.show_tab(1);
        assert!(server_of(&app.loaded.borrow().profile).contains("proxy.example"));
        assert!(server_on_disk(folder.path()).contains("proxy.example"));
    }

    #[test]
    fn a_typed_server_is_taken_when_its_tab_is_closed() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = typing_a_server(folder.path());
        let _ = app.close_tab(0);
        assert!(app.settings.is_none());
        assert!(server_of(&app.loaded.borrow().profile).contains("proxy.example"));
        assert!(server_on_disk(folder.path()).contains("proxy.example"));
    }

    /// Leaves the settings for another page in the same tab, and expects the typed server to
    /// have been taken.
    fn taken_when_left_by(leave: impl FnOnce(&mut App)) {
        let folder = tempfile::tempdir().expect("a folder");
        let mut app = typing_a_server(folder.path());
        leave(&mut app);
        assert!(server_of(&app.loaded.borrow().profile).contains("proxy.example"));
        assert!(server_on_disk(folder.path()).contains("proxy.example"));
    }

    #[test]
    fn a_typed_server_is_taken_when_downloads_open_in_its_tab_and_back() {
        taken_when_left_by(|app| {
            let _ = app.open_downloads();
            assert!(server_of(&app.loaded.borrow().profile).contains("proxy.example"));
            let _ = app.close_downloads_page();
        });
    }

    #[test]
    fn a_typed_server_is_taken_when_history_opens_in_its_tab() {
        taken_when_left_by(|app| {
            let _ = app.open_history();
        });
    }

    #[test]
    fn a_typed_server_is_taken_when_bookmarks_open_in_its_tab() {
        taken_when_left_by(|app| {
            let _ = app.open_bookmarks(BookmarkOpenAt::Top);
        });
    }

    #[test]
    fn a_typed_server_is_taken_on_back_out_of_the_settings() {
        taken_when_left_by(|app| {
            let _ = app.close_settings_page();
            assert!(app.settings.is_none());
        });
    }

    #[test]
    fn a_typed_server_is_written_when_the_window_is_closed() {
        let folder = tempfile::tempdir().expect("a folder");
        let app = typing_a_server(folder.path());
        drop(app);
        assert!(server_on_disk(folder.path()).contains("proxy.example"));
    }
}
