// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A tab goes from one window to another, or to a window of its own (rules WN5 and WN6 of
//! `docs/design/ux/windows.md`). What goes with the tab is `app/moved.rs`'s to say.

use super::*;
use crate::tab::TabId;

/// A window on the screen, as far as a tab that is let go has to know it.
#[derive(Clone, Copy, Debug)]
struct Pane {
    number: u64,
    /// Its top left corner on the screen; not every system says where its windows are.
    corner: Option<Point>,
    /// Its size in its own logical pixels, and how many of the screen's one of them is: the
    /// scale of its monitor times that of its text. Corners and points of the screen are in
    /// the screen's pixels, which are the same for monitors of different scales.
    size: Size,
    scale: f32,
}

/// Where a tab that was dragged out of its window has been let go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drop {
    /// On the row of tabs of the window with this number, at this distance from its left edge.
    Row(u64, f32),
    /// Anywhere else: it gets a window of its own.
    Elsewhere,
}

/// Where the pointer of `source`, at `at` in that window, is among the `others`, the one that is
/// in front first. The source window lies over them all, as it has the pointer.
fn dropped_on(source: Pane, others: &[Pane], at: Point) -> Drop {
    let Some(corner) = source.corner else {
        return Drop::Elsewhere;
    };
    let screen = Point::new(
        corner.x + at.x * source.scale,
        corner.y + at.y * source.scale,
    );
    let within = |pane: &Pane| {
        let corner = pane.corner?;
        let at = Point::new(
            (screen.x - corner.x) / pane.scale,
            (screen.y - corner.y) / pane.scale,
        );
        (at.x >= 0.0 && at.y >= 0.0 && at.x < pane.size.width && at.y < pane.size.height)
            .then_some(at)
    };
    if within(&source).is_some() {
        return Drop::Elsewhere;
    }
    match others
        .iter()
        .find_map(|pane| Some((pane.number, within(pane)?)))
    {
        Some((number, at)) if at.y < moved::row_height() => Drop::Row(number, at.x),
        _ => Drop::Elsewhere,
    }
}

/// Where the system says a window is: its corner in the logical pixels of the monitor that it
/// is on, and that monitor's scale.
pub(super) type Place = (window::Id, Option<Point>, f32);

/// The window of `app`, which the system says is at `corner` on a monitor of this scale.
fn pane(app: &App, corner: Option<Point>, scale: f32) -> Pane {
    Pane {
        number: app.number,
        corner: corner.map(|corner| Point::new(corner.x * scale, corner.y * scale)),
        size: Size::new(app.window_width, app.window_height),
        scale: app.text_scale * scale,
    }
}

impl Windows {
    /// Tells the window in this place which others a tab of it may move to, for the tab's menu.
    pub(super) fn tell_of_others(&mut self, at: usize) {
        if self.open.len() < 2 && self.open[at].1.other_windows.is_empty() {
            return;
        }
        let kind = self.open[at].1.kind;
        let others = self
            .open
            .iter()
            .enumerate()
            .filter(|(other, (_, app))| {
                *other != at && moved::may_move(kind, app.kind) && !app.is_closing()
            })
            .map(|(_, (_, app))| (app.number, app.tab_name(app.tabs.active())))
            .collect();
        self.open[at].1.other_windows = others;
    }

    /// Does what a tab's menu or a drag has asked for.
    pub(super) fn move_asked(&mut self) -> Task<Routed> {
        let Some((from, request)) = self
            .open
            .iter_mut()
            .find_map(|(id, app)| Some((*id, app.tab_move.take()?)))
        else {
            return Task::none();
        };
        match request {
            moved::Request::Menu {
                tab,
                to: moved::To::New,
            } => self
                .move_to_new_window(from, tab)
                .unwrap_or_else(Task::none),
            moved::Request::Menu {
                tab,
                to: moved::To::Window(number),
            } => self
                .move_to_window(from, tab, number, None)
                .unwrap_or_else(Task::none),
            // The system is asked where the windows are.
            moved::Request::Drag { .. } => Task::batch(self.open.iter().map(|(id, _)| {
                let id = *id;
                window::position(id).then(move |corner| {
                    window::scale_factor(id).map(move |scale| (id, corner, scale))
                })
            }))
            .collect()
            .map(move |places| Routed::Dropped {
                from,
                request: request.clone(),
                places,
            }),
        }
    }

    /// A tab that was dragged out of the window `from` is let go, with the windows at `places`.
    pub(super) fn dropped(
        &mut self,
        from: window::Id,
        request: moved::Request,
        places: &[Place],
    ) -> Task<Routed> {
        let moved::Request::Drag {
            tab,
            at,
            place,
            group,
        } = request
        else {
            return Task::none();
        };
        let Some(source) = self.at(from) else {
            return Task::none();
        };
        let placed = |id: window::Id, app: &App| {
            let (corner, scale) = places
                .iter()
                .find_map(|(window, corner, scale)| (*window == id).then_some((*corner, *scale)))
                .unwrap_or((None, 1.0));
            pane(app, corner, scale)
        };
        // The highest first; a window that never had the keyboard is under those that had.
        let mut others: Vec<(Option<usize>, Pane)> = self
            .open
            .iter()
            .rev()
            .filter(|(id, _)| *id != from)
            .map(|(id, app)| {
                let height = self.stack.iter().position(|other| other == id);
                (height, placed(*id, app))
            })
            .collect();
        others.sort_by_key(|(height, _)| std::cmp::Reverse(*height));
        let others: Vec<Pane> = others.into_iter().map(|(_, pane)| pane).collect();
        let done = match dropped_on(placed(from, &self.open[source].1), &others, at) {
            Drop::Row(number, x) => self.move_to_window(from, tab, number, Some(x)),
            // A window's only tab has a window of its own already (rule WN5).
            Drop::Elsewhere if self.open[source].1.tabs.len() > 1 => {
                self.move_to_new_window(from, tab)
            },
            Drop::Elsewhere => None,
        };
        // It may not go there: it goes back to where it was (rule WN6).
        done.unwrap_or_else(|| {
            let back = self.open[source].1.put_back_dragged(tab, place, group);
            let app = &mut self.open[source].1;
            scoped(from, app.settle(back))
        })
    }

    /// Moves the tab to the window with the number `number`, which comes to the front; `x` is
    /// where on its row the tab was let go. Nothing if it may not go there.
    fn move_to_window(
        &mut self,
        from: window::Id,
        tab: TabId,
        number: u64,
        x: Option<f32>,
    ) -> Option<Task<Routed>> {
        let source = self.at(from)?;
        let target = self.open.iter().position(|(_, app)| app.number == number)?;
        // A window that is closing, or asks whether it may, would take the tab with it.
        if source == target || self.open[target].1.is_closing() {
            return None;
        }
        let id = self.open[target].0;
        let under = x.and_then(|x| self.open[target].1.tab_under(x));
        let moved = {
            let (from, to) = two(&mut self.open, source, target);
            moved::move_between(from, to, tab)?
        };
        let mut came = moved.to;
        if let Some(under) = under {
            came = came.chain(self.open[target].1.put_where_dropped(under));
        }
        self.raise(id);
        let came = Task::batch([
            scoped(id, self.open[target].1.settle(came)),
            window::gain_focus(id),
        ]);
        let left = if moved.emptied {
            self.take_out(source);
            window::close(from)
        } else {
            scoped(from, self.open[source].1.settle(moved.from))
        };
        Some(Task::batch([came, left, self.follow(Some(id))]))
    }

    /// Opens a window and moves the tab there. Nothing if the window has no engine or the page
    /// cannot move now.
    fn move_to_new_window(&mut self, from: window::Id, tab: TabId) -> Option<Task<Routed>> {
        let source = self.at(from)?;
        if self.open[source].1.tabs.len() < 2 {
            return None;
        }
        let mut app = self.open[source].1.for_moved_tab();
        let placeholder = app.tabs.active().id;
        let Some(moved) = moved::move_between(&mut self.open[source].1, &mut app, tab) else {
            // The window is not opened, and its row leaves what is kept of the tabs.
            app.put_tabs_away();
            return None;
        };
        let mut came = moved.to;
        if let Some(index) = app.tabs.place_of(placeholder) {
            came = came.chain(app.close_tab(index));
        }
        let came = app.settle(came);
        let left = self.open[source].1.settle(moved.from);
        let opened = self.add(app, came);
        Some(Task::batch([opened, scoped(from, left)]))
    }
}

/// Two different windows of the list, both to be changed.
fn two(open: &mut [(window::Id, App)], first: usize, second: usize) -> (&mut App, &mut App) {
    if first < second {
        let (head, tail) = open.split_at_mut(second);
        (&mut head[first].1, &mut tail[0].1)
    } else {
        let (head, tail) = open.split_at_mut(first);
        (&mut tail[0].1, &mut head[second].1)
    }
}

#[cfg(test)]
mod tests;
