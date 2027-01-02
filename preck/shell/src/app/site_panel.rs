// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The site button, its panel, and the switch for blocking on a site.

use super::*;

impl App {
    /// The switch `blocking.enabled`: blocking is on for all sites or off for all sites. Where
    /// no blocker was started there is nothing to turn on, and the page says so.
    pub(super) fn apply_blocking(&mut self) {
        if self.options.lists.is_some() {
            self.site.set_blocking_on(settings_window::blocking_on(
                &self.loaded.borrow().profile,
                &self.context,
            ));
        }
    }

    /// Tells the engine what the settings say of cookies of embedded sites (issue #2390).
    pub(super) fn apply_embedded(&mut self) {
        if let Some(engine) = &self.engine {
            engine.set_embedded(&settings_window::embedded(
                &self.loaded.borrow().profile,
                &self.context,
            ));
        }
    }

    /// The site of the page on screen ([`App::page_address`]).
    fn page_address_site(&self) -> Option<String> {
        crate::site::site_key(&self.page_address())
    }

    /// Tells the engine which sites may open tabs by themselves.
    pub(super) fn apply_popup_sites(&self) {
        if let Some(engine) = &self.engine {
            engine.set_popup_sites(&self.loaded.borrow().profile.lists.popups);
        }
    }

    /// The button of the section "New tabs": the site on screen is allowed to open
    /// tabs by itself, or that is taken back.
    fn turn_new_tabs(&mut self) -> Task<Message> {
        let Some(site) = self.page_address_site() else {
            return Task::none();
        };
        if self.kind == WindowKind::Private {
            return Task::none();
        }
        let mut profile = self.loaded.borrow().profile.clone();
        let sites = &mut profile.lists.popups;
        if sites.contains(&site) {
            sites.retain(|other| *other != site);
        } else {
            sites.push(site);
            sites.sort();
        }
        self.loaded.borrow_mut().keep(&profile);
        self.apply_popup_sites();
        self.settings_follow();
        self.set_focus(Focus::Panel(Control::NewTabs))
    }

    /// What the panel says of the sites embedded in the page: nothing while they are allowed
    /// everywhere. A private window always refuses them, whatever the settings say.
    fn embedded_state(&self) -> Option<crate::panel::Embedded> {
        let site = crate::site::site_key(&self.page_address())?;
        let loaded = self.loaded.borrow();
        let private = self.kind == WindowKind::Private;
        (private || settings_window::embedded(&loaded.profile, &self.context).refused).then(|| {
            crate::panel::Embedded {
                refused: self.site.asked_another_site() || self.site.keeps_another_site(&site),
                excepted: !private && loaded.profile.lists.excepted.contains(&site),
                private,
            }
        })
    }

    /// The button of the section "Embedded sites": the exception for the site on screen
    /// is made or taken back, and the page is loaded again. A private window keeps none.
    fn turn_embedded(&mut self) -> Task<Message> {
        let Some(site) = crate::site::site_key(&self.page_address()) else {
            return Task::none();
        };
        if self.kind == WindowKind::Private {
            return Task::none();
        }
        let mut profile = self.loaded.borrow().profile.clone();
        let sites = &mut profile.lists.excepted;
        if sites.contains(&site) {
            sites.retain(|other| *other != site);
        } else {
            sites.push(site.clone());
            sites.sort();
        }
        self.loaded.borrow_mut().keep(&profile);
        self.apply_embedded();
        self.settings_follow();
        self.site.keep_another_site(&site);
        if let Some(engine) = &self.engine {
            engine.reload();
        }
        self.set_focus(Focus::Panel(Control::Embedded))
    }

    /// Opens the panel of the site button, with the keyboard on its heading (rule SK1), or closes
    /// it if it is open, with the keyboard back on the button (rule SK3).
    pub(super) fn toggle_site_panel(&mut self) -> Task<Message> {
        self.leave_menu();
        // While a question is open the site button takes the keyboard into it and does not open
        // the panel (rules SP9 and PL6).
        if self.access_state().question.is_some() {
            return self.set_focus(Focus::Question(QuestionStop::Sentence));
        }
        if self.site.is_open() {
            self.site.close_panel();
            return self.set_focus(Focus::Site);
        }
        self.site.open_panel();
        self.panel_closed_by_page = false;
        self.set_focus(Focus::Heading)
    }

    /// Whether the row of the panel's list for this control is open, if it is a row that opens.
    pub(super) fn panel_row_expanded(&self, control: Control) -> Option<bool> {
        let panel = self.access_state().panel?;
        panel
            .sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .find_map(|row| match row {
                Row::Button {
                    control: row_control,
                    expanded,
                    ..
                } if *row_control == control => *expanded,
                _ => None,
            })
    }

    /// A control of the panel was pressed, with the mouse, a key or an assistive tool.
    pub(super) fn panel_press(&mut self, control: Control) -> Task<Message> {
        // The rows of what the site may do belong to the answers that the window keeps.
        if let Some(task) = self.permission_row_pressed(control) {
            return task;
        }
        if control == Control::Embedded {
            return self.turn_embedded();
        }
        if control == Control::NewTabs {
            return self.turn_new_tabs();
        }
        let address = self.page_address();
        let pressed = self.site.press(control, &address);
        self.keep_off_sites();
        // Where the keyboard goes: into the list, to its "Back"; out of it, to "Show" (section
        // 9.1); and otherwise it stays where it was pressed.
        let focus = match control {
            Control::Show | Control::UpdateList => Focus::Panel(Control::Back),
            Control::Back => Focus::Panel(Control::Show),
            // The question starts on "Cancel", and both its answers lead back to the button it
            // came from (rules SD3 and SD5).
            Control::ClearData => Focus::Panel(Control::ClearCancel),
            Control::ClearCancel | Control::ClearConfirm => Focus::Panel(Control::ClearData),
            other => Focus::Panel(other),
        };
        let moved = self.set_focus(focus);
        let task = match pressed {
            Pressed::Nothing => Task::none(),
            // Step 2 of "Site not working?": the report opens, about the page that is on screen
            // (NR1). The panel is closed by it, and the keyboard is on the report's first stop.
            Pressed::Report => return self.open_report(report_rules::Kind::Site),
            Pressed::Reload => {
                if let Some(engine) = &self.engine {
                    engine.reload();
                }
                Task::none()
            },
            Pressed::Clear(site) => {
                self.clear_site(site);
                Task::none()
            },
            Pressed::Copy(text) => {
                self.tabs.active_mut().notice = Some(strings::LIST_COPIED.to_owned());
                self.copy(text)
            },
        };
        Task::batch([moved, task])
    }

    /// Clears the cookies and data of `site` for the windows of this kind, and loads its open
    /// pages again (rules SD5 and SD7). The other windows follow ([`App::reload_cleared`]).
    fn clear_site(&mut self, site: String) {
        let Some(engine) = &self.engine else {
            return;
        };
        let on_disk = engine.clear_site(&site, self.kind);
        engine.reload_site(&site);
        self.tabs.active_mut().notice = Some(if on_disk {
            strings::site_cleared(&site)
        } else {
            strings::history::COOKIES_NOT_SAVED.to_owned()
        });
        self.cleared_site = Some(site);
    }

    /// Another window of the same kind cleared `site`: its pages here are loaded again.
    pub(super) fn reload_cleared(&self, site: &str) {
        if let Some(engine) = &self.engine {
            engine.reload_site(site);
        }
    }

    /// The panel of the site button, with the rows of what the site may do (section 8).
    pub(super) fn site_panel(&self) -> Option<crate::panel::Panel> {
        let panel = self.site.panel(&self.page_address())?;
        Some(
            if self.tabs.active().content == Content::Web && self.ours().is_none() {
                let panel = match self.page_address_site() {
                    Some(site) => {
                        let private = self.kind == WindowKind::Private;
                        let allowed =
                            !private && self.loaded.borrow().profile.lists.popups.contains(&site);
                        panel.with_new_tabs(self.site.tab_blocked(), allowed, private)
                    },
                    None => panel,
                };
                let panel = match self.embedded_state() {
                    Some(embedded) => panel.with_embedded(embedded),
                    None => panel,
                };
                let panel = panel.with_permissions(
                    &self.permissions.rows(),
                    self.permissions.weeks(),
                    self.engine.as_ref().is_some_and(|engine| {
                        engine.source() == crate::permission::location::Source::Place &&
                            engine.place().is_none()
                    }),
                );
                // The system's service gave the page no position (rule LS4): the panel says why.
                match (
                    self.engine.as_ref().and_then(Engine::system_trouble),
                    crate::permission::location::System::this(),
                ) {
                    (Some(trouble), Some(system)) => panel.with_system_trouble(system, trouble),
                    _ => panel,
                }
            } else {
                panel
            },
        )
    }

    /// Whether the tab shows a page of the web that the engine drew: the only page that can ask.
    pub(super) fn shows_a_site(&self) -> bool {
        self.tabs.active().content == Content::Web && self.ours().is_none()
    }
}
