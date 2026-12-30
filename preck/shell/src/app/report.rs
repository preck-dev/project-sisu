// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The report page: what opens it, what its controls do, and where the keyboard goes on it
//! (`report_page.rs` has the rules, `report_view.rs` the drawing).

use super::*;

impl App {
    /// The report page, if the tab shows it.
    pub(super) fn report_screen(&self) -> Option<report_page::Screen> {
        let tab = self.tabs.active();
        if tab.content == Content::Report {
            tab.report.as_ref().map(ReportPage::screen)
        } else {
            None
        }
    }

    /// The stop of the report page with this number.
    pub(super) fn report_stop_at(&self, index: usize) -> Option<ReportStop> {
        self.report_screen()?.stops.get(index).copied()
    }

    /// The number of this stop on the report page, if it has it.
    pub(super) fn report_stop_index(&self, stop: ReportStop) -> Option<usize> {
        self.report_screen()?
            .stops
            .iter()
            .position(|other| *other == stop)
    }

    /// Puts the report's text in the field that shows it again. It is done when the report
    /// changes, and not otherwise, so that a selection stays while it is read (rule NR5).
    pub(super) fn refresh_report_text(&mut self) {
        let text = self
            .tabs
            .active()
            .report
            .as_ref()
            .map(ReportPage::text)
            .unwrap_or_default();
        self.report_text = text_editor::Content::with_text(&text);
    }

    /// What the report says about the browser and the tab it was opened from, taken once (rule
    /// NR3). The protection line is what the browser does: its settings do not exist yet (#79,
    /// #129), so they are the ones of the mode that opens first, and nothing here can change them.
    pub(super) fn report_facts(&self, kind: report_rules::Kind) -> report_rules::Facts {
        let platform = report_rules::platform();
        let version = report_rules::version();
        if kind == report_rules::Kind::Browser {
            return report_rules::Facts::browser(version, &platform);
        }
        let tab = self.tabs.active();
        let address = tab
            .page
            .url
            .clone()
            .filter(|url| url != "about:blank")
            .unwrap_or_default();
        let host = line::host_of(&address).unwrap_or_default();
        let mut facts = report_rules::Facts::site(&host, &address, version, &platform);
        let ours = self.ours();
        // What was on screen in the tab: the heading of a page of ours, or the line (NR4).
        facts.shown = match &ours {
            Some(screen) => Some(screen.heading.clone()),
            None => self.notice.row(&host).map(|row| row.sentence),
        };
        facts.engine_said = ours
            .as_ref()
            .and(tab.page.failure.as_ref())
            .map(|failure| failure.reason.clone());
        facts.blocking = match self.site.blocking_for_report(&address) {
            crate::site_button::Blocking::On => report_rules::Blocking::On,
            crate::site_button::Blocking::OffHere => report_rules::Blocking::OffForThisSite,
            crate::site_button::Blocking::OffEverywhere => report_rules::Blocking::OffForAllSites,
            crate::site_button::Blocking::NotWorking => report_rules::Blocking::NotWorking,
        };
        facts.blocked = self.site.blocked_addresses();
        facts.window = self.kind;
        let loaded = self.loaded.borrow();
        let embedded = settings_window::embedded(&loaded.profile, &self.context);
        let excepted = crate::site::site_key(&address)
            .is_some_and(|site| loaded.profile.lists.excepted.contains(&site));
        let private = self.kind == WindowKind::Private;
        facts.cookies = if private || (embedded.refused && !excepted) {
            report_rules::Cookies::Blocked
        } else {
            report_rules::Cookies::Allowed
        };
        facts
    }

    /// Opens the report page in this tab, in the place of the page, which stays behind it (the
    /// window has one tab, so the page cannot open beside it as rule NR1 says). The keyboard goes
    /// to its first stop (rule NK2). Nothing is asked of the engine.
    pub(super) fn open_report(&mut self, kind: report_rules::Kind) -> Task<Message> {
        let facts = self.report_facts(kind);
        self.site.close_panel();
        let tab = self.tabs.active_mut();
        if tab.content != Content::Report {
            tab.return_to = tab.content;
        }
        tab.content = Content::Report;
        tab.report = Some(ReportPage::new(facts));
        tab.address = REPORT_ADDRESS.to_owned();
        tab.address_edited = false;
        tab.notice = None;
        self.refresh_report_text();
        self.set_focus(Focus::Stop(0))
    }

    /// Leaves the report page for the page it was opened from, which was there all the time (rule
    /// NR13: the report is gone).
    pub(super) fn close_report(&mut self) -> Task<Message> {
        let tab = self.tabs.active_mut();
        let back = match tab.return_to {
            Content::Report => Content::default(),
            other => other,
        };
        tab.content = back;
        tab.report = None;
        tab.restore_address();
        // The settings page, if that is where the report was opened from, is shown again as it
        // was left; when the window has let go of it meanwhile, it is opened afresh.
        if back == Content::Settings && self.settings.is_none() {
            self.show_settings(OpenAt::Menu);
        }
        self.refresh_report_text();
        self.set_focus(match back {
            Content::Start(StartPage::NewTab) => Focus::Address,
            _ => Focus::Page,
        })
    }

    /// Presses the stop of the report page with this number: a choice, a tick, "Copy the report"
    /// or a button that opens a page. Copying puts the text of the page, and nothing else, on the
    /// clipboard (NR5); opening a page asks for the one address of the button, with nothing of
    /// the report in it (NW3), in this tab, in the place of the report.
    pub(super) fn report_press(&mut self, index: usize) -> Task<Message> {
        let Some(report) = self.tabs.active_mut().report.as_mut() else {
            return Task::none();
        };
        let pressed = report.press(index);
        self.refresh_report_text();
        match pressed {
            ReportPressed::Nothing => Task::none(),
            ReportPressed::Copy(text) => self.copy(text),
            ReportPressed::Open(address) => {
                let Ok(url) = Url::parse(address) else {
                    return Task::none();
                };
                self.notice.document_started(false);
                let tab = self.tabs.active_mut();
                tab.content = Content::Web;
                tab.report = None;
                tab.address = url.to_string();
                tab.address_edited = false;
                tab.notice = None;
                if let Some(engine) = &self.engine {
                    engine.load(url);
                }
                self.set_focus(Focus::Page)
            },
        }
    }

    /// Arrow keys on the group of choices of the report page choose, as in any group of choices:
    /// Left and Up the one before, Right and Down the one after, and the first where none was
    /// chosen (rule NR8: the page never chooses). `None` for any other key or place.
    pub(super) fn report_arrow(&mut self, shortcut: Shortcut) -> Option<Task<Message>> {
        if shortcut.ctrl || shortcut.alt || shortcut.shift {
            return None;
        }
        let by = match shortcut.key {
            Key::Left | Key::Up => -1,
            Key::Right | Key::Down => 1,
            _ => return None,
        };
        let state = self.access_state();
        let screen = state.report.as_ref()?;
        match state.focus {
            Focus::Stop(index) if screen.stops.get(index) == Some(&ReportStop::Problems) => {},
            _ => return None,
        }
        if let Some(report) = self.tabs.active_mut().report.as_mut() {
            report.step_problem(by);
        }
        self.refresh_report_text();
        // The arrow moved the choice, which is where the keyboard is in the group.
        self.note(Cause::Key {
            travels: true,
            moved: false,
        });
        Some(Task::none())
    }

    /// What Iced has to do when the keyboard goes to a stop of the report page: the description
    /// and the report's text are Iced's own fields and are given the keyboard, so that a person
    /// can write and select in them; any other stop takes it from them. The page is scrolled to
    /// the stop, so that the ring is in sight. `None` where the report page has nothing to say
    /// about it.
    pub(super) fn report_focus_task(&self, focus: Focus) -> Option<Task<Message>> {
        let Focus::Stop(index) = focus else {
            return None;
        };
        let screen = self.report_screen()?;
        let stop = *screen.stops.get(index)?;
        let ratio = if screen.stops.len() > 1 {
            index as f32 / (screen.stops.len() - 1) as f32
        } else {
            0.0
        };
        let scroll = operation::snap_to(
            report_view::scroll_id(),
            scrollable::RelativeOffset {
                x: None,
                y: Some(ratio),
            },
        );
        let keyboard = match stop {
            ReportStop::Describe => operation::focus(report_view::describe_id()),
            ReportStop::Text => operation::focus(report_view::text_id()),
            _ => widget::operate(widget::operation::focusable::unfocus::<Message>()),
        };
        Some(Task::batch([keyboard, scroll]))
    }
}
