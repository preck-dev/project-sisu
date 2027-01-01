// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The menu of the right mouse button that a page of a tab waits with (issue #2492,
//! `docs/design/ux/page-menu.md`): the engine's request is kept here until the window answers
//! it. A request that is dropped is answered by the engine as dismissed.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use servo::{
    ContextMenu, ContextMenuAction, ContextMenuElementInformationFlags, ContextMenuItem,
    EmbedderControlId, PrivateSession,
};

use super::select::ASKED;
use super::{Engine, InputArea};
use crate::new_tab::Leave;
use crate::page_menu::Facts;

/// How long the window waits for the picture that "Copy picture" asks a page for: the five
/// seconds that the first process gives it (check 28), and one for the way.
pub const PICTURE_WAIT: Duration = Duration::from_secs(6);

/// When "Copy picture" was chosen, as long as the page's picture has not come.
#[derive(Default)]
pub(super) struct AwaitedPicture(Cell<Option<Instant>>);

impl AwaitedPicture {
    fn asked(&self, now: Instant) {
        self.0.set(Some(now));
    }

    /// A picture came: whether it is one that was waited for, and in time.
    pub(super) fn arrived(&self, now: Instant) -> bool {
        self.0
            .take()
            .is_some_and(|asked| now.duration_since(asked) < PICTURE_WAIT)
    }

    /// Whether the wait is over without a picture. Said once.
    fn given_up(&self, now: Instant) -> bool {
        let over = self
            .0
            .get()
            .is_some_and(|asked| now.duration_since(asked) >= PICTURE_WAIT);
        if over {
            self.0.set(None);
        }
        over
    }
}

/// What the window has to know to draw the menu.
pub struct MenuAsk {
    /// Which request this is: the answer names it.
    pub number: u64,
    /// Where the press was, in physical pixels from the page's top left corner.
    pub area: InputArea,
    pub facts: Facts,
}

/// The request of one tab.
#[derive(Default)]
pub(super) struct Menus {
    /// The number of the menu, the request, and the press that it used up.
    open: RefCell<Option<(u64, ContextMenu, Press)>>,
}

/// When the person pressed, and the number of that input (`Shared::pressed`).
type Press = (Instant, u64);

impl Menus {
    pub(super) fn show(&self, menu: ContextMenu, press: Press) {
        let number = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        *self.open.borrow_mut() = Some((number, menu, press));
    }

    /// The engine takes `control` away. If that is the open menu, the answer is the press that
    /// it used up.
    pub(super) fn hide(&self, control: EmbedderControlId) -> Option<Press> {
        self.open
            .borrow_mut()
            .take_if(|(_, menu, _)| menu.id() == control)
            .map(|(_, _, press)| press)
    }

    pub(super) fn drop_all(&self) {
        *self.open.borrow_mut() = None;
    }

    pub(super) fn number(&self) -> Option<u64> {
        self.open.borrow().as_ref().map(|(number, ..)| *number)
    }

    fn take(&self, asked: u64) -> Option<ContextMenu> {
        self.open
            .borrow_mut()
            .take_if(|(number, ..)| *number == asked)
            .map(|(_, menu, _)| menu)
    }
}

/// How many characters of the marked text the window keeps.
const SELECTED_KEPT: usize = 1000;

/// The beginning of the marked text. The page's process cuts it too, but that is its word.
fn beginning(text: &str) -> String {
    text.chars().take(SELECTED_KEPT).collect()
}

/// What the engine says of the place that was pressed.
fn facts(menu: &ContextMenu) -> Facts {
    let info = menu.element_info();
    let enabled = |wanted: ContextMenuAction| {
        menu.items().iter().any(|item| {
            matches!(item, ContextMenuItem::Item { action, enabled: true, .. } if *action == wanted)
        })
    };
    let editable = info
        .flags
        .contains(ContextMenuElementInformationFlags::EditableText);
    Facts {
        link: info.link_url.clone(),
        picture: info.image_url.clone(),
        can_copy_picture: enabled(ContextMenuAction::CopyImage),
        selected: menu.selected_text().map(beginning),
        editable,
        can_cut: enabled(ContextMenuAction::Cut),
        can_copy: enabled(ContextMenuAction::Copy),
        can_paste: enabled(ContextMenuAction::Paste),
        can_select_all: enabled(ContextMenuAction::SelectAll),
        can_go_back: enabled(ContextMenuAction::GoBack),
        can_go_forward: enabled(ContextMenuAction::GoForward),
        page: None,
    }
}

impl Engine {
    /// The menu that the shown tab waits with, if it has one.
    pub fn menu_ask(&self) -> Option<MenuAsk> {
        let view = self.view();
        let open = view.shared.menu.open.borrow();
        let (number, menu, _) = open.as_ref()?;
        let area = menu.position();
        let mut facts = facts(menu);
        facts.page = view.webview.url();
        Some(MenuAsk {
            number: *number,
            area: self.in_window(InputArea {
                x: area.min.x as f32,
                y: area.min.y as f32,
                width: 0.0,
                height: 0.0,
                secret: false,
            }),
            facts,
        })
    }

    /// Answers the menu with this number, of whichever tab, with what the page's process is to
    /// do. It is the person's act on that page. A tab that it opens is opened behind.
    pub fn menu_act(&self, asked: u64, action: ContextMenuAction) {
        for view in &self.views {
            let Some(menu) = view.shared.menu.take(asked) else {
                continue;
            };
            if action == ContextMenuAction::CopyImage {
                view.shared.awaited_picture.asked(Instant::now());
            }
            let input = menu.select_for_user(action);
            view.shared.leave.set(Leave::Given {
                at: Instant::now(),
                behind: true,
                input: input.into(),
            });
            return;
        }
    }

    /// The menu with this number is closed without a choice for the page.
    pub fn dismiss_menu(&self, asked: u64) {
        for view in &self.views {
            if let Some(menu) = view.shared.menu.take(asked) {
                menu.dismiss();
                return;
            }
        }
    }

    /// Whether a page that "Copy picture" asked for its picture has not given it in time. Each
    /// such choice is said once.
    pub fn take_picture_not_copied(&self) -> bool {
        let now = Instant::now();
        // Every view is looked at, so that none is left to be said again: no `any`, which stops
        // at the first.
        let mut any = false;
        for view in &self.views {
            any |= view.shared.awaited_picture.given_up(now);
        }
        any
    }

    /// The private session of the shown page, if it is a private one: for what the window
    /// fetches for that page.
    pub fn shown_private_session(&self) -> Option<PrivateSession> {
        self.view()
            .private
            .then(|| self.servo.network_manager().private_session())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_waited_for_once_and_not_for_ever() {
        let start = Instant::now();
        let just_in_time = start + PICTURE_WAIT - Duration::from_millis(1);
        let waited = AwaitedPicture::default();
        assert!(!waited.arrived(start), "one that nobody asked for");
        assert!(!waited.given_up(start + PICTURE_WAIT));

        waited.asked(start);
        assert!(!waited.given_up(just_in_time));
        assert!(waited.arrived(just_in_time));
        assert!(!waited.given_up(start + PICTURE_WAIT), "it came");

        waited.asked(start);
        assert!(waited.given_up(start + PICTURE_WAIT));
        assert!(!waited.given_up(start + PICTURE_WAIT), "said twice");
        assert!(!waited.arrived(start + PICTURE_WAIT), "copied after all");

        waited.asked(start);
        assert!(!waited.arrived(start + PICTURE_WAIT), "too late");
    }

    #[test]
    fn only_the_beginning_of_a_long_marked_text_is_kept() {
        assert_eq!(beginning("short"), "short");
        let long = "é".repeat(SELECTED_KEPT + 5);
        assert_eq!(beginning(&long).chars().count(), SELECTED_KEPT);
    }
}
