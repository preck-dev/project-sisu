// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with zoom (`docs/design/ux/find-and-zoom.md`, rules PZ1 to PZ7): the keys
//! and Ctrl+wheel, what is kept for each site, giving each page of the engine the zoom it has,
//! and the indicator in the address field.
//!
//! The steps, the memory and the file ([`crate::zoom`]) have no window in them. This file gives
//! the engine's pages their zoom and draws the indicator.

use std::collections::HashMap;
use std::path::Path;

use super::*;
use crate::zoom::store::Store as ZoomStore;
use crate::zoom::{self, Indicator, Memory, Place};

/// The id of the indicator in Iced, for the place the tree reports.
pub(super) const INDICATOR_ID: &str = "zoom-indicator";
/// How far the wheel turns for one step, in lines. A touchpad sends many small pixel deltas;
/// they add up to this before the zoom takes a step.
const LINES_PER_STEP: f32 = 1.0;
/// How many pixels count as a line, for a wheel that reports pixels.
const PIXELS_PER_LINE: f32 = 60.0;

/// What the window keeps of zoom.
pub(super) struct ZoomState {
    memory: Memory,
    store: Option<ZoomStore>,
    /// Whether Ctrl is held down, which turns the wheel into zoom (rule PZ1).
    pub(super) ctrl: bool,
    /// What the wheel has turned since the last step.
    wheel: f32,
    /// What each tab's page was last given: the address it had, and the version of the memory.
    /// The engine is told again only when one of them changes, so that this costs nothing while
    /// the window is busy.
    applied: HashMap<TabId, (Option<String>, u64)>,
}

impl ZoomState {
    /// Reads the zoom of a profile folder, or none.
    pub(super) fn read(profile: Option<&Path>) -> Memory {
        let store = profile.map(ZoomStore::new);
        let opened = store.as_ref().map(ZoomStore::open).unwrap_or_default();
        if let Some(why) = &opened.unreadable {
            eprintln!(
                "preck-shell: the file of zoom levels could not be read, and is left as it is: {why}"
            );
        }
        Memory::new(opened.hosts, opened.unreadable)
    }

    /// What a window keeps of zoom, over the memory of the program.
    pub(super) fn over(memory: Memory, profile: Option<&Path>) -> ZoomState {
        ZoomState {
            memory,
            store: profile.map(ZoomStore::new),
            ctrl: false,
            wheel: 0.0,
            applied: HashMap::new(),
        }
    }

    /// Says what kind of window the zoom is in.
    pub(super) fn set_window(&mut self, window: WindowKind) {
        self.memory.set_window(window);
    }

    /// See [`Memory::take_page`].
    pub(super) fn take_page(&mut self, tab: TabId) -> Option<(String, f32)> {
        self.memory.take_page(tab)
    }

    /// See [`Memory::put_page`].
    pub(super) fn put_page(&mut self, tab: TabId, page: Option<(String, f32)>) {
        self.memory.put_page(tab, page);
    }

    /// Ctrl was pressed or let go.
    pub(super) fn hold_ctrl(&mut self, held: bool) {
        self.ctrl = held;
        if !held {
            self.wheel = 0.0;
        }
    }
}

impl App {
    /// The place that the zoom of the page that a tab shows is kept for, if the tab shows a page
    /// of the web.
    fn zoom_place(&self, tab: &Tab) -> Option<Place> {
        if tab.content != Content::Web {
            return None;
        }
        let url = tab
            .page
            .url
            .as_deref()
            .filter(|url| *url != "about:blank")?;
        Some(Place::of(url))
    }

    /// The setting "Zoom for web pages" is the zoom that a page has when nothing was set for it
    /// (rule PZ4).
    pub(super) fn set_default_zoom(&mut self) {
        let factor = settings_window::zoom(&self.loaded.borrow().profile, &self.context);
        self.zoom.memory.set_default(factor);
        if let Some(engine) = &self.engine {
            engine.set_default_zoom(factor);
        }
        self.zoom_follow();
    }

    /// Gives each page of the engine the zoom that its address has, when that is not what it was
    /// given last (rule PZ7). Called after every message.
    pub(super) fn zoom_follow(&mut self) {
        let Some(engine) = &self.engine else {
            return;
        };
        let version = self.zoom.memory.version();
        for (index, tab) in self.tabs.iter().enumerate() {
            let now = (tab.page.url.clone(), version);
            if self.zoom.applied.get(&tab.id) == Some(&now) {
                continue;
            }
            self.zoom.applied.insert(tab.id, now);
            if let Some(place) = self.zoom_place(tab) {
                engine.set_zoom_of(index, self.zoom.memory.effective(tab.id, &place));
            }
        }
        // A closed tab keeps nothing.
        let open: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        let closed: Vec<TabId> = self
            .zoom
            .applied
            .keys()
            .filter(|id| !open.contains(id))
            .copied()
            .collect();
        for id in closed {
            self.zoom.applied.remove(&id);
            self.zoom.memory.forget(id);
        }
    }

    /// Writes the zoom of the hosts, if it changed (rule PZ3).
    fn zoom_write(&mut self) {
        if !self.zoom.memory.take_changed() {
            return;
        }
        if let Some(store) = &self.zoom.store &&
            let Err(error) = store.write(&self.zoom.memory.hosts())
        {
            eprintln!(
                "preck-shell: the zoom levels could not be written to the profile folder: {error}"
            );
        }
    }

    /// Ctrl+Plus, Ctrl+Minus, Ctrl+0, and the indicator (rules PZ1, PZ4 and PZ5).
    pub(super) fn run_zoom_command(&mut self, command: Command) -> Task<Message> {
        let Some(place) = self.zoom_place(self.tabs.active()) else {
            return Task::none();
        };
        let tab = self.tabs.active().id;
        let now = self.zoom.memory.effective(tab, &place);
        let next = match command {
            Command::ZoomIn => zoom::step(now, true),
            Command::ZoomOut => zoom::step(now, false),
            _ => self.zoom.memory.default_zoom(),
        };
        self.zoom.memory.set(tab, &place, next);
        self.zoom_write();
        self.zoom_follow();
        Task::none()
    }

    /// The wheel turned with Ctrl held down over the page: up zooms in, down zooms out, one step
    /// for each line (rule PZ1).
    pub(super) fn zoom_wheel(&mut self, delta: mouse::ScrollDelta) -> Task<Message> {
        let lines = match delta {
            mouse::ScrollDelta::Lines { y, .. } => y,
            mouse::ScrollDelta::Pixels { y, .. } => y / PIXELS_PER_LINE,
        };
        self.zoom.wheel += lines;
        let mut task = Task::none();
        while self.zoom.wheel.abs() >= LINES_PER_STEP {
            let up = self.zoom.wheel > 0.0;
            self.zoom.wheel -= LINES_PER_STEP.copysign(self.zoom.wheel);
            task = self.run_zoom_command(if up {
                Command::ZoomIn
            } else {
                Command::ZoomOut
            });
        }
        task
    }

    /// The zoom of the page that is shown, in percent, if it is a page that can be zoomed.
    pub(super) fn zoom_percent(&self) -> Option<u32> {
        let tab = self.tabs.active();
        let place = self.zoom_place(tab)?;
        if self.ours().is_some() || self.engine.is_none() {
            return None;
        }
        Some(zoom::percent_of(self.zoom.memory.effective(tab.id, &place)))
    }

    /// What the address field shows for the page that is shown: the indicator, if its zoom is not
    /// the default (rule PZ5).
    pub(super) fn zoom_indicator(&self) -> Option<Indicator> {
        let tab = self.tabs.active();
        let place = self.zoom_place(tab)?;
        if self.ours().is_some() {
            return None;
        }
        self.zoom.memory.indicator(tab.id, &place)
    }

    /// The zoom button in the address field, left of the star (rule PZ5).
    pub(super) fn zoom_button(&self, indicator: Indicator, focused: bool) -> Element<'_, Message> {
        let paint = self.paint;
        let face = crate::animate::button(
            paint,
            button(
                text(indicator.shown())
                    .size(look::SMALL_TEXT)
                    .height(Fill)
                    .align_y(iced::Center),
            )
            .height(look::ZOOM_BUTTON)
            .padding([0.0, look::ZOOM_PADDING])
            .on_press(Message::Pressed(Command::ZoomReset)),
            paint.small_button(),
            true,
        );
        let tip = container(text(indicator.description()).size(look::SMALL_TEXT))
            .padding(look::GAP)
            .style(paint.panel());
        container(
            container(tooltip(face, tip, tooltip::Position::Bottom))
                .padding(look::RING_WIDTH + look::RING_GAP)
                .style(paint.ring(focused)),
        )
        .id(widget::Id::new(INDICATOR_ID))
        .into()
    }
}
