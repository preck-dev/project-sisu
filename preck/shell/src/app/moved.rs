// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A tab that leaves its window for another (rules WN5 and WN6 of
//! `docs/design/ux/windows.md`): what a window is asked for by the tab's menu or a drag, and what
//! goes with the tab. The page is not loaded again: the engine moves its view to the other
//! window's rendering context. `app/windows.rs` knows the windows and does the asking's work.

use super::*;
use crate::group_row::Hit;
use crate::tab::TabId;
use crate::tab::group::Group;
use crate::window_kind::WindowKind;

/// How far beyond the row of tabs the pointer is let go before the tab counts as dragged out.
const OUT_OF_ROW: f32 = look::TAB_HEIGHT / 2.0;

/// Where a tab is asked to go by its menu.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum To {
    New,
    /// The window with this number.
    Window(u64),
}

/// What a window asks of the program about one of its tabs.
#[derive(Clone, Debug)]
pub(super) enum Request {
    /// The tab's menu.
    Menu { tab: TabId, to: To },
    /// The tab was dragged out of the row and let go with the pointer at `at`, in this window's
    /// logical pixels. `place` and `group` are what it had at the press, where it goes back to
    /// if it may not go where it was let go.
    Drag {
        tab: TabId,
        at: Point,
        place: usize,
        group: Option<Group>,
    },
}

/// Whether a tab of a window of the kind `from` may go to a window of the kind `to`: never
/// between an ordinary and a private window (rule WN6).
pub(super) fn may_move(from: WindowKind, to: WindowKind) -> bool {
    from == to
}

/// How high the row of tabs is, in logical pixels.
pub(super) fn row_height() -> f32 {
    2.0 * look::STRIP_PADDING + look::TAB_HEIGHT + 2.0 * look::RING_WIDTH
}

/// Whether the pointer at `at` is out of the row of tabs of a window `width` wide.
pub(super) fn out_of_row(at: Point, width: f32) -> bool {
    at.y > row_height() + OUT_OF_ROW ||
        at.y < -OUT_OF_ROW ||
        at.x < -OUT_OF_ROW ||
        at.x > width + OUT_OF_ROW
}

/// What the two windows do after a tab has gone from one to the other.
pub(super) struct Moved {
    pub(super) from: Task<Message>,
    pub(super) to: Task<Message>,
    /// The window that the tab left has no tab: it is to be closed.
    pub(super) emptied: bool,
}

/// Takes the tab with this number from the window `from` to the end of the row of `to`, where it
/// is shown. Nothing changes, and there is no answer, if the windows are of different kinds, the
/// tab is not there, or the engine cannot move its page now.
pub(super) fn move_between(from: &mut App, to: &mut App, id: TabId) -> Option<Moved> {
    if !may_move(from.kind, to.kind) {
        return None;
    }
    let index = from.tabs.place_of(id)?;
    let was_shown = index == from.tabs.active_index();
    let emptied = from.tabs.len() == 1;
    // Which tab the list shows once this one is gone.
    let mut after = from.tabs.clone();
    after.take(index);
    // A proxy server that was typed is taken before its page is left.
    from.take_settings_draft();
    match (&mut from.engine, &mut to.engine) {
        (Some(left), Some(coming)) => {
            if !left.move_tab_to(index, after.active_index(), coming) {
                return None;
            }
        },
        (None, None) => {},
        _ => return None,
    }

    // What goes with the tab leaves the first window.
    let (tab, parked, permissions) = if emptied {
        let tab = from.tabs.active().clone();
        let parked = from.exchange(Parked::default());
        (tab, parked, from.permissions.take_tab(id))
    } else {
        let tab = from.tabs.take(index)?;
        let parked = if was_shown {
            let coming = from.tabs.active().id;
            let incoming = from.parked.remove(&coming).unwrap_or_default();
            let parked = from.exchange(incoming);
            from.permissions.select_tab(coming);
            parked
        } else {
            from.parked.remove(&id).unwrap_or_default()
        };
        (tab, parked, from.permissions.take_tab(id))
    };
    let zoom = from.zoom.take_page(id);
    if let Focus::Tab(at) = from.focus &&
        at > index
    {
        from.focus = Focus::Tab(at - 1);
    }
    let left = if emptied {
        Task::none()
    } else {
        from.refresh_settings();
        if was_shown {
            from.tab_shown()
        } else {
            from.reveal_active()
        }
    };

    // And comes to the second, after its last tab.
    let settings = tab.content == Content::Settings;
    let place = to.tabs.open(Tab { used: 0, ..tab });
    let new = to.tabs.get(place)?.id;
    if let Some(permissions) = permissions {
        to.permissions.put_tab(new, permissions);
    }
    to.parked.insert(new, parked);
    to.zoom.put_page(new, zoom);
    let mut shown = to.show_tab(place);
    // A window has one page of settings: the one that came takes the place of its own.
    let own = to
        .tabs
        .iter()
        .position(|tab| tab.content == Content::Settings && tab.id != new);
    if settings && let Some(own) = own {
        shown = shown.chain(to.close_tab(own));
    }
    Some(Moved {
        from: left,
        to: shown,
        emptied,
    })
}

impl App {
    /// The pointer is at `at` while the button is held that was pressed on the row.
    pub(super) fn pointer_at(&mut self, at: Point) -> Task<Message> {
        // Along the row it is the row that tells a drag from a press (`Hand::dragging`), in its
        // own coordinates. A pull out of the row is a drag however straight it goes.
        if out_of_row(at, self.window_width) {
            self.hand.pulled_out();
        }
        self.drag.at = Some(at);
        if out_of_row(at, self.window_width) {
            // A hold that was running marks nothing while the tab is leaving.
            self.let_go_of_onto();
            Task::none()
        } else if self.tabs_pointer.is_none() {
            // What is held follows the pointer also where the row itself does not hear of
            // it: a little above or below, and over what stands beside it.
            self.drag_to(at.x - self.row_left())
        } else {
            // The row hears of the pointer itself, and sooner: this position may be an old one.
            Task::none()
        }
    }

    /// How far from the window's left edge the row of tabs begins.
    fn row_left(&self) -> f32 {
        look::GAP + self.mark_room()
    }

    /// The button was let go, wherever the pointer is. A tab that was dragged out of the row is
    /// asked to leave the window (rule WN5). Over the row, the row has seen to it already;
    /// just beside it, where the row does not hear of the pointer, it is dropped here as there.
    pub(super) fn let_go_outside(&mut self) -> Task<Message> {
        if let Some(at) = self.drag.at &&
            self.hand.is_moving() &&
            out_of_row(at, self.window_width) &&
            let Some((tab, place, group)) = self.take_held_tab()
        {
            self.tab_move = Some(Request::Drag {
                tab,
                at,
                place,
                group,
            });
        } else if self.tabs_pointer.is_none() &&
            self.drag
                .at
                .is_none_or(|at| !out_of_row(at, self.window_width))
        {
            return self.drop_held().1;
        }
        self.hand.release();
        Task::none()
    }

    /// Puts a tab that was dragged out, and may not go where it was let go, back in the place and
    /// group it had.
    pub(super) fn put_back_dragged(
        &mut self,
        tab: TabId,
        place: usize,
        group: Option<Group>,
    ) -> Task<Message> {
        let Some(from) = self.tabs.place_of(tab) else {
            return Task::none();
        };
        match self.tabs.put_home(from, place, group) {
            Some((from, to)) => self.follow_move(from, to),
            None => Task::none(),
        }
    }

    /// The tab of the row that is at `x` of the window. To be asked before a tab arrives: the
    /// person let it go on the row without it, and with it the tabs may be narrower or the row
    /// scrolled.
    pub(super) fn tab_under(&self, x: f32) -> Option<TabId> {
        match self.strip_now().hit(x - self.row_left(), self.tab_scroll) {
            Some(Hit::Tab(at)) => self.tabs.get(at).map(|tab| tab.id),
            _ => None,
        }
    }

    /// Puts the shown tab, which has just come to this window, in the place of `under`, the tab
    /// it was let go on.
    pub(super) fn put_where_dropped(&mut self, under: TabId) -> Task<Message> {
        match self.tabs.place_of(under) {
            Some(at) => self.move_tab(self.tabs.active_index(), at),
            None => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_is_out_of_the_row_only_well_beyond_it() {
        let inside = Point::new(10.0, row_height() + OUT_OF_ROW);
        assert!(!out_of_row(inside, 800.0));
        for at in [
            Point::new(10.0, row_height() + OUT_OF_ROW + 1.0),
            Point::new(10.0, -OUT_OF_ROW - 1.0),
            Point::new(-OUT_OF_ROW - 1.0, 10.0),
            Point::new(800.0 + OUT_OF_ROW + 1.0, 10.0),
        ] {
            assert!(out_of_row(at, 800.0), "{at:?}");
        }
    }
}
