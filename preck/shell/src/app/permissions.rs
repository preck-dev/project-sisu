// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What sites may do: the questions, the answers and what is remembered (`permission/`, issue
//! #322; the rules are in `docs/design/ux/permission-prompts.md`).

use super::*;

/// Whether a page of ours that has appeared takes the keyboard from where it is. A crash comes
/// unasked, so its page takes it only from the page: a person who types in the address field
/// goes on typing, and their Space presses no button.
fn takes_keyboard(screen: &notice::Screen, focus: Focus) -> bool {
    !screen.is_crash() || matches!(focus, Focus::Page | Focus::Stop(_))
}

impl App {
    /// When a page of ours has appeared, the keyboard goes to its first button (rule NK2): "Try
    /// again" on a page for a load that failed, "Go back" on a warning, and the page itself on the
    /// one page that has no button. A page is new when its address or the number of loads that
    /// have finished is not what it was, so that a page that fails again after "Try again" is new.
    pub(super) fn focus_new_notice(&mut self) -> Task<Message> {
        let screen = self.ours();
        let key = screen.as_ref().map(|screen| {
            let page = &self.tabs.active().page;
            // The page of a lost process stands before the engine's own page for it has loaded,
            // and stays the same page when that has: the keyboard is not taken a second time.
            let loads = if screen.is_crash() {
                u64::MAX
            } else {
                page.loads
            };
            // A page for a failure that stays while the next page is on its way is the same
            // page, whatever address the tab has by then.
            let address = match &page.failure {
                Some(failure) if !screen.is_crash() => Some(failure.address.clone()),
                _ => page.url.clone(),
            };
            (address.unwrap_or_default(), loads)
        });
        if key == self.notice_shown {
            return Task::none();
        }
        self.notice_shown.clone_from(&key);
        match (key, screen) {
            (Some(_), Some(screen)) if takes_keyboard(&screen, self.focus) => {
                // The leak test of the proxy reads this line to see which page is shown
                // (`etc/ci/check_proxy_leaks.py`, XT3). It names no address.
                if screen.which == notice::Which::Proxy {
                    eprintln!("preck-shell: {}", screen.sentences.join(" "));
                }
                self.set_focus(match screen.first_stop() {
                    Some(index) => Focus::Stop(index),
                    None => Focus::Page,
                })
            },
            _ => Task::none(),
        }
    }

    /// Asks, as an assistive tool does through the adapter, for something to be done to the link
    /// of the page's tree that has this name. If the reader has no such link, the self-check
    /// fails, and says so.
    pub(super) fn ask_of_link(&mut self, name: &str, action: AccessAction) -> Task<Message> {
        let facts: PageFacts = self
            .access
            .reader
            .as_ref()
            .map(Reader::facts)
            .unwrap_or_default();
        match facts.links.iter().find(|link| link.name == name) {
            Some(link) => self.access_action(ActionRequest {
                action,
                target_tree: link.tree,
                target_node: link.node,
                data: None,
            }),
            None => self.perform(Action::Finish(Err(format!(
                "the page's tree has no link named {name:?}, to ask {action:?} of"
            )))),
        }
    }

    /// Takes the settings of the profile that decide what sites may ask for and how long an
    /// allowance that is not used lasts (section 16), and the answers that the profile holds.
    /// What has gone unused for long enough is taken back at once (rule PU4).
    pub(super) fn apply_permission_settings(&mut self) {
        let _taken = self
            .permissions
            .start(&self.loaded.borrow().profile, &self.context);
        self.keep_permissions();
    }

    /// Writes the answers into the profile if they changed (rule PA8). "Allow this time" changes
    /// nothing that is written.
    pub(super) fn keep_permissions(&mut self) {
        self.permissions.keep(&mut self.loaded.borrow_mut());
        self.settings_follow();
    }

    /// Looks at the page and at what the engine asked, once for each round of the pump.
    pub(super) fn permissions_step(&mut self, asks: Vec<PermissionAsk>) {
        let asks = self.allow_location_for_the_check(asks);
        let tab = self.tabs.active();
        // A page that a page of the window's own stands in front of (Settings, say) is the same
        // document, and not in front: what it was allowed "this time" goes on, and its question
        // is there when the page is shown again (rules PQ9 and PA4 with LQ3 of
        // `docs/design/location.md`).
        let address = tab.page.url.clone().filter(|url| {
            (self.shows_a_site() || tab.content.leaves_the_page_behind()) && url != "about:blank"
        });
        // A tab of a window without the keyboard is behind (rules WN4 and PG4).
        let front = self.shows_a_site() && self.focused;
        let new_document = std::mem::take(&mut self.new_document);
        let step = self.held.step_in(
            &mut self.permissions,
            address.as_deref(),
            new_document,
            asks,
            front,
        );
        if let Some(had_question) = step.replaced {
            self.question_gone(had_question);
        }
        // The question hangs where the panel does (rule PQ5), so the panel gives way.
        if step
            .outcomes
            .iter()
            .any(|outcome| matches!(outcome, PermissionOutcome::Question(_)))
        {
            self.site.close_panel();
        }
        let _taken = self.permissions.new_day_maybe();
        // A page that watches the position is using the place on each day that it does so (rule
        // PU3), so an allowance of a site that is kept open is not taken back.
        if front &&
            self.engine.as_ref().is_some_and(|engine| {
                engine.is_watching() &&
                    (engine.place().is_some() ||
                        engine.source() == crate::permission::location::Source::System)
            })
        {
            self.permissions.used(&[crate::permission::Kind::Location]);
        }
        self.keep_permissions();
    }

    /// The question closed because its document was replaced (rule PQ9): what the page asked is
    /// refused, nothing is remembered, and the person is told.
    pub(super) fn question_gone(&mut self, had_question: bool) {
        if had_question {
            self.tabs.active_mut().notice = Some(strings::permission::SAID_GONE.to_owned());
            if matches!(self.focus, Focus::Question(_)) {
                self.focus = Focus::Page;
            }
        }
    }

    /// A press of the left button on a part of the window that is not the question (rule PK9): on
    /// the toolbar, say. It closes the question, as a click on the page does, and goes on to what
    /// was pressed. It is not a click on the page, so it does not count for the next request of
    /// a page.
    pub(super) fn press_outside_question(&mut self) -> Task<Message> {
        let Some(question) = self.permissions.question() else {
            return Task::none();
        };
        match self.permissions.click_outside() {
            Some(closed) => self.question_closed(&closed, None, question.said_closed()),
            None => Task::none(),
        }
    }

    /// One of the three answers was pressed, with the pointer, a key or an assistive tool.
    pub(super) fn answer_question(&mut self, answer: PermissionAnswer) -> Task<Message> {
        let Some(question) = self.permissions.question() else {
            return Task::none();
        };
        match self.permissions.press(answer) {
            (AnswerPressed::Answered(given), Some(closed)) => {
                self.question_closed(&closed, Some(given), question.said_after(given))
            },
            _ => Task::none(),
        }
    }

    /// Escape in the question: it closes without an answer, and nothing is remembered (rules PA7
    /// and PK6).
    pub(super) fn close_question(&mut self) -> Task<Message> {
        let Some(question) = self.permissions.question() else {
            return Task::none();
        };
        match self.permissions.dismiss() {
            Some(closed) => self.question_closed(&closed, None, question.said_closed()),
            None => Task::none(),
        }
    }

    /// What the window does when a question is over: what the engine asked is answered, the
    /// keyboard goes back to where it was (rule PK7), and the person is told what was done
    /// (rule PS4).
    pub(super) fn question_closed(
        &mut self,
        closed: &PermissionClosed,
        answer: Option<PermissionAnswer>,
        said: String,
    ) -> Task<Message> {
        self.held.answered(&mut self.permissions, closed, answer);
        self.tabs.active_mut().notice = Some(said);
        self.keep_permissions();
        if matches!(self.focus, Focus::Question(_)) {
            let back = self.question_from;
            return self.set_focus(back);
        }
        Task::none()
    }

    /// "Close" on the card that shows a notification, with the pointer, a key or an assistive
    /// tool: the card goes and the next one, if there is one, takes its place. The keyboard, if
    /// it was on the button, goes to the page.
    pub(super) fn close_notification(&mut self) -> Task<Message> {
        if !self.notifications.close() {
            return Task::none();
        }
        self.settle_focus().unwrap_or_else(Task::none)
    }

    /// The label beside the site button was pressed. After a blocked request, the panel opens,
    /// with the keyboard on the row of that kind (section 11.1). The label "No place chosen"
    /// opens Settings at the place instead (rule LQ3 of `docs/design/location.md`), in the tab of
    /// the page: Back shows the page again.
    pub(super) fn blocked_press(&mut self) -> Task<Message> {
        let kind = self
            .permissions
            .blocked_kinds()
            .and_then(|kinds| kinds.first().copied());
        if kind.is_none() && self.engine.as_ref().is_some_and(Engine::told_no_place) {
            return self.open_settings(OpenAt::Place);
        }
        self.site.open_panel();
        self.panel_closed_by_page = false;
        match kind {
            Some(kind) => self.set_focus(Focus::Panel(Control::Remove(kind))),
            None => self.set_focus(Focus::Heading),
        }
    }

    /// "Remove" and "Show the question" in the panel (rules PL3 and PL4).
    pub(super) fn permission_row_pressed(&mut self, control: Control) -> Option<Task<Message>> {
        match control {
            Control::Remove(kind) => {
                self.permissions.remove(kind);
                // The page that is open is told nothing new, but its document must forget what
                // it was answered, so that the next request asks again (rule PL3).
                if let Some(engine) = &self.engine {
                    engine.reset_permission(kind);
                }
                self.keep_permissions();
                self.tabs.active_mut().notice = None;
                Some(self.set_focus(Focus::Heading))
            },
            Control::Ask(kind) => {
                self.permissions.show_question(kind)?;
                self.site.close_panel();
                self.question_from = Focus::Page;
                Some(self.set_focus(Focus::Question(QuestionStop::Sentence)))
            },
            Control::ChoosePlace => {
                self.site.close_panel();
                Some(self.open_settings(OpenAt::Place))
            },
            // "Settings for all sites" (rule SD8): the panel closes and Settings opens at
            // "Privacy and protection". Nothing is changed by it.
            Control::Settings => Some(self.open_settings(OpenAt::OpenSettings)),
            // "Open Windows settings", under the line that says that Windows does not let this
            // program use the location (rule LS4 of `docs/design/location.md`). The panel stays
            // open.
            Control::OpenSystemSettings => {
                crate::engine::open_system_location_settings();
                Some(Task::none())
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::PageState;

    #[test]
    fn a_crash_takes_the_keyboard_only_from_the_page() {
        let page = PageState {
            url: Some("https://example.org/".to_owned()),
            crashed: Some("gone".to_owned()),
            ..PageState::default()
        };
        let crash = notice::State::default()
            .screen(&page)
            .expect("a page of ours");
        for focus in [Focus::Page, Focus::Stop(1)] {
            assert!(takes_keyboard(&crash, focus), "{focus:?}");
        }
        for focus in [Focus::Address, Focus::Find, Focus::Tab(0), Focus::Line(0)] {
            assert!(!takes_keyboard(&crash, focus), "{focus:?}");
        }
    }
}
