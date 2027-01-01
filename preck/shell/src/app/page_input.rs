// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The keyboard and the input method as they reach the page, and the page's own pointer.

use super::*;

impl App {
    /// A click on the page, as the pointer meets it (rules PG1 and PK9): it counts as a click
    /// for the next request, and it closes the question, unless the question has only just
    /// appeared. The click reaches the page either way.
    pub(super) fn page_clicked(&mut self) -> Task<Message> {
        let Some(question) = self.permissions.question() else {
            self.permissions.click_on_page();
            return Task::none();
        };
        match self.permissions.click_elsewhere() {
            Some(closed) => self.question_closed(&closed, None, question.said_closed()),
            None => Task::none(),
        }
    }

    /// Whether key presses go to the page of the web that the engine draws: the keyboard is on
    /// the page (focus rules of issue #117), and the tab shows that page and not one of the
    /// window's own, nor the panel of the site button, which keeps Tab to itself.
    ///
    /// The open drop-down list of a `<select>` is the page's: the page is not told that the
    /// keyboard left it, and it is given no key.
    ///
    /// While a typed address is on its way, the page that is still shown has no keyboard: what
    /// is typed then must not go into one of its fields (issue #2607).
    pub(super) fn page_has_keyboard(&self) -> bool {
        self.page_has_keyboard_at(self.focus)
    }

    /// [`App::page_has_keyboard`], with the keyboard of the window at `focus`.
    fn page_has_keyboard_at(&self, focus: Focus) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|engine| !engine.awaits_document()) &&
            matches!(focus, Focus::Page | Focus::Select(_)) &&
            self.tabs.active().content == Content::Web &&
            self.ours().is_none() &&
            !self.site.is_open()
    }

    /// Whether this message tells of a press that has done its work (`key_used`): the press
    /// itself, heard after what it did, its repeats or its release. Nothing else is to act on
    /// it, neither the page nor a page of the window's own.
    pub(super) fn used_press_takes(&mut self, message: &Message) -> bool {
        let Some(used) = &self.key_used else {
            return false;
        };
        // By the key alone: the keys held with it may have changed since.
        let used = used.rsplit('+').next();
        let is_used = |keys: &str| keys.rsplit('+').next() == used;
        let is_used_key = |key: &keyboard::Key| {
            keys::chord(key, keyboard::Modifiers::empty()).is_some_and(|name| is_used(&name))
        };
        match message {
            Message::Key(shortcut) => is_used(&shortcut.describe()),
            Message::Chord(chord) => is_used(chord),
            Message::PageKey(keyboard::Event::KeyPressed { key, .. }) => is_used_key(key),
            Message::PageKey(keyboard::Event::KeyReleased { key, .. }) => {
                let released = is_used_key(key);
                if released {
                    self.key_used = None;
                }
                released
            },
            _ => false,
        }
    }

    /// A key was pressed or released. If the keyboard is on the page, and the key is not one that
    /// the window keeps (the table of commands, and the keys that the person gave a command), the
    /// page gets it. A press that counts for the permission questions is a click on the page for
    /// them (rule PG1).
    pub(super) fn page_key(&mut self, event: &keyboard::Event) {
        // A key that the drop-down list took, or takes, is not the page's.
        if self.select_keeps(event) {
            return;
        }
        let on_page = self.page_has_keyboard();
        // Typing in the page ends what was said of the groups. Only there: the Enter that folded
        // a group from its label comes this way too, and so does its release.
        if on_page && matches!(event, keyboard::Event::KeyPressed { .. }) {
            self.tabs_said = None;
        }
        let tab = self.tabs.active();
        let loaded = self.loaded.borrow();
        let owner = Owner {
            profile: &loaded.profile,
            // Escape puts the address back when the field was edited or a message is shown.
            escape_has_work: tab.address_edited || tab.notice.is_some(),
        };
        let decision = self.page_keys.decide(event, &owner, on_page);
        drop(loaded);
        let Decision::Deliver { event, activation } = decision else {
            return;
        };
        // A press of Escape while a page loads stops the load, if the page leaves the key alone.
        let repeated = event.event.repeat;
        let stops = event.event.key == servo::Key::Named(servo::NamedKey::Escape) &&
            event.event.state == servo::KeyState::Down &&
            self.can_stop();
        let input = self.engine.as_ref().and_then(|engine| {
            if stops {
                engine.escape_key(event);
                None
            } else {
                Some(engine.key(event))
            }
        });
        if activation {
            self.permissions.click_on_page();
            // One tab for each press; a key that is held down gives no second one (rule NT5).
            if !repeated &&
                let Some(input) = input &&
                let Some(engine) = &self.engine
            {
                engine.give_leave(input, self.zoom.ctrl);
            }
        }
    }

    /// What the system's input method composed or committed goes to the field of the page that
    /// takes text, if the keyboard is on the page and a field has asked for an input method.
    pub(super) fn page_ime(&mut self, event: &input_method::Event) {
        if !self.page_has_keyboard() || self.select.is_some() {
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        if engine.input_area().is_none() {
            return;
        }
        if let Some(ime) = keys::ime_event(event) {
            engine.ime(ime);
        }
    }

    /// Tells the engine that the page has the keyboard, or has not, when that changed.
    ///
    /// The menu of a tab takes the keys, but leaves the page its focus, as menus of other
    /// browsers do (issue #2581): while it is open, the page is judged by where the keyboard
    /// goes back to.
    pub(super) fn tell_page_about_the_keyboard(&mut self) {
        let focus = match (self.focus, self.tab_menu) {
            (Focus::TabMenu(_), Some(open)) => self.before_tab_menu(open),
            (focus, _) => focus,
        };
        let has = self.page_has_keyboard_at(focus);
        if has != self.page_told {
            self.page_told = has;
            if let Some(engine) = &self.engine {
                engine.set_has_keyboard(has);
            }
        }
    }

    /// Where the system's input method goes: beside the field of the page that takes text, while
    /// the keyboard is on the page.
    pub(super) fn page_input_field(&self) -> Option<InputField> {
        if !self.page_has_keyboard() {
            return None;
        }
        let area = self.engine.as_ref()?.input_area()?;
        let scale = self.pixel_scale();
        Some(InputField {
            area: Rectangle::new(
                Point::new(area.x / scale, area.y / scale),
                Size::new(area.width / scale, area.height / scale),
            ),
            secret: area.secret,
        })
    }
}
