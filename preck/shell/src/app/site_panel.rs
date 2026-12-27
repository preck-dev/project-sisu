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
        let address = self.page_address();
        let pressed = self.site.press(control, &address);
        self.keep_off_sites();
        // Where the keyboard goes: into the list, to its "Back"; out of it, to "Show" (section
        // 9.1); and otherwise it stays where it was pressed.
        let focus = match control {
            Control::Show | Control::UpdateList => Focus::Panel(Control::Back),
            Control::Back => Focus::Panel(Control::Show),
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
            Pressed::Copy(text) => {
                self.tabs.active_mut().notice = Some(strings::LIST_COPIED.to_owned());
                self.copy(text)
            },
        };
        Task::batch([moved, task])
    }

    /// The panel of the site button, with the rows of what the site may do (section 8).
    pub(super) fn site_panel(&self) -> Option<crate::panel::Panel> {
        let panel = self.site.panel(&self.page_address())?;
        Some(
            if self.tabs.active().content == Content::Web && self.ours().is_none() {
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
