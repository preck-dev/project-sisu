// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with the search field of the new tab page, with "Customise this page"
//! and with the drawn background (issue #2661).
//!
//! The search field has no code of its own for what is typed: its text is the tab's address, so
//! the suggestions and Enter are those of the address field (`app/address.rs`). Only the place of
//! the panel of suggestions differs.

use super::*;
use crate::new_tab_view::{NewTabSaid, search_id};
use crate::settings::profile::change;
use crate::site_icon::SiteIcon;
use crate::start_page::{PanelItem, Shows, Stop};

/// How long the size of the window must have stayed before the background is drawn for it.
const SIZE_RESTS_AFTER: Duration = Duration::from_millis(200);

/// What is above the panel of suggestions under the search field, over what is above the one
/// under the address field: the top of the page, one row of tiles and the field.
const ABOVE_SEARCH: f32 = 260.0;

impl App {
    /// What the person chose to have on the new tab page.
    pub(super) fn new_tab_shows(&self) -> Shows {
        settings_window::new_tab_shows(&self.loaded.borrow().profile, &self.context)
    }

    /// Whether the tab shown is a new tab page that has things on it. A private window's page
    /// has only words.
    pub(super) fn shows_new_tab(&self) -> bool {
        !self.kind.is_private() && self.tabs.active().content == Content::Start(StartPage::NewTab)
    }

    /// Whether "Customise this page" is open.
    pub(super) fn customising(&self) -> bool {
        self.shows_new_tab() && self.customising == Some(self.tabs.active().id)
    }

    pub(super) fn stop_of(&self, wanted: Stop) -> Option<usize> {
        self.page_stops().iter().position(|stop| *stop == wanted)
    }

    /// Whether this is the search field of the new tab page.
    pub(super) fn in_search(&self, focus: Focus) -> bool {
        matches!(focus, Focus::Stop(index) if self.page_stops().get(index) == Some(&Stop::Search))
    }

    /// Whether the keyboard is where an address is typed.
    pub(super) fn typing_address(&self, focus: Focus) -> bool {
        focus == Focus::Address || self.in_search(focus)
    }

    /// How many rows of suggestions fit under the field that is typed in.
    pub(super) fn suggestion_rows(&self) -> usize {
        let above = if self.in_search(self.focus) {
            ABOVE_SEARCH + (self.tile_rows() as f32 - 1.0) * new_tab_view::TILE_ROW
        } else {
            0.0
        };
        suggest_view::rows_that_fit(self.window_height - above)
    }

    /// How many rows of tiles stand above the search field, \"Add a site\" among them.
    fn tile_rows(&self) -> usize {
        if !self.new_tab_shows().sites {
            return 0;
        }
        new_tab_view::tile_rows(self.window_width, &self.tiles)
    }

    pub(super) fn new_tab_said(&mut self, said: NewTabSaid) -> Task<Message> {
        match said {
            NewTabSaid::Typed(typed) => self.type_search(typed),
            NewTabSaid::Submitted => self.handle(Message::AddressSubmitted),
            NewTabSaid::Customise => self.toggle_customise(),
            NewTabSaid::Panel(item) => self.press_panel(item),
        }
    }

    /// Text in the search field, from a person or from an assistive tool.
    pub(super) fn type_search(&mut self, typed: String) -> Task<Message> {
        let Some(index) = self.stop_of(Stop::Search) else {
            return Task::none();
        };
        // Who types in the field has the keyboard there, also after a click into it.
        self.focus = Focus::Stop(index);
        self.type_address(typed)
    }

    /// Iced's field takes the keyboard from a click on itself, and gives it up on a click
    /// anywhere else.
    pub(super) fn search_focused(&mut self, focused: bool) {
        if focused {
            self.site.close_panel();
            if let Some(index) = self.stop_of(Stop::Search) {
                self.focus = Focus::Stop(index);
            }
        } else {
            if self.in_search(self.focus) {
                self.focus = Focus::Page;
            }
            // A press that began in the panel keeps it until it is over.
            if self.suggestions_below && !self.suggestions_held {
                self.close_panel_of_field();
            }
        }
    }

    /// The field is Iced's own, and is given the keyboard as the others are.
    pub(super) fn search_focus_task(&self, focus: Focus) -> Option<Task<Message>> {
        self.in_search(focus).then(|| {
            Task::batch([
                operation::focus(search_id()),
                operation::move_cursor_to_end(search_id()),
            ])
        })
    }

    /// The suggestions that hang under the address field: none while they stand under the
    /// search field.
    pub(super) fn hung_suggestions(&self) -> Option<&Suggestions> {
        self.suggestions
            .as_ref()
            .filter(|_| !self.suggestions_below)
    }

    /// The suggestions under the search field, made when the page is drawn.
    pub(super) fn suggestions_under_search(
        &self,
        paint: Paint,
    ) -> Option<new_tab_view::Suggested<'_, Message>> {
        let panel = self
            .suggestions
            .as_ref()
            .filter(|_| self.suggestions_below && self.shows_new_tab())?;
        let scale = self.pixel_scale();
        let made = move || {
            let icons = self.suggestion_icons(panel);
            suggest_view::panel(
                paint,
                panel,
                &icons,
                // The field is narrow: the panel shares its room as in a narrow window.
                suggest_view::Place {
                    window_width: 0.0,
                    scale,
                },
                Message::SuggestionPressed,
                Message::AddressSubmitted,
                Message::SuggestionsHeld,
            )
        };
        Some(new_tab_view::Suggested {
            height: suggest_view::height(panel),
            panel: Box::new(made),
        })
    }

    /// The site icon of each row that has one.
    pub(super) fn suggestion_icons(&self, panel: &Suggestions) -> Vec<Option<SiteIcon>> {
        panel
            .rows
            .iter()
            .map(|row| {
                let place = self.tabs.place_of(row.tab?)?;
                self.tabs.get(place)?.site_icon().cloned()
            })
            .collect()
    }

    pub(super) fn toggle_customise(&mut self) -> Task<Message> {
        if !self.shows_new_tab() {
            return Task::none();
        }
        self.customising = (!self.customising()).then(|| self.tabs.active().id);
        let button = self.stop_of(Stop::Customise);
        self.set_focus(button.map_or(Focus::Page, Focus::Stop))
    }

    /// A switch or a background of the panel: kept in the settings file, as the settings page
    /// keeps it, and seen at once.
    pub(super) fn press_panel(&mut self, item: PanelItem) -> Task<Message> {
        if !self.customising() {
            return Task::none();
        }
        let (id, value) = item.change(self.new_tab_shows());
        let changed = change(&self.context, &self.loaded.borrow().profile, id, value);
        if changed.ok {
            self.apply_profile(&changed.after);
        }
        // What is above the panel in the round of Tab may have gone or come, the tiles too.
        self.refresh_tiles();
        let place = self.stop_of(Stop::Panel(item));
        self.set_focus(place.map_or(Focus::Page, Focus::Stop))
    }

    /// Escape closes "Customise this page".
    pub(super) fn new_tab_key(&mut self, shortcut: Shortcut) -> Option<Task<Message>> {
        let plain = !shortcut.ctrl && !shortcut.alt && !shortcut.shift;
        if !plain || shortcut.key != Key::Escape || !self.customising() {
            return None;
        }
        // Escape closes the suggestions first.
        if self.suggestions.is_some() {
            return None;
        }
        Some(self.toggle_customise())
    }

    /// The window has another size: the background that is there is shown stretched until the
    /// size has rested, so that dragging a side of the window does not draw at every step.
    pub(super) fn background_resized(&mut self) -> Task<Message> {
        if self.backdrop.borrow().is_none() {
            return Task::none();
        }
        self.resizes += 1;
        self.resizing = true;
        let count = self.resizes;
        Task::perform(address::after(SIZE_RESTS_AFTER), move |()| {
            Message::SizeRested(count)
        })
    }

    pub(super) fn size_rested(&mut self, count: u64) {
        if count == self.resizes {
            self.resizing = false;
        }
    }

    /// The background of the new tab page for the window's size, kept. Its picture is drawn when
    /// a graphics card first shows it.
    pub(super) fn backdrop(
        &self,
        chosen: Backdrop,
    ) -> Option<crate::backdrop_view::BackdropPicture> {
        let pixels = |length: f32| (length * self.pixel_scale()).round().max(0.0) as u32;
        let size = (
            pixels(self.window_width),
            pixels(self.window_height - look::CHROME_HEIGHT as f32),
        );
        let mut kept = self.backdrop.borrow_mut();
        let draw = kept.as_ref().is_none_or(|((drawn, which), _)| {
            *which != chosen || (*drawn != size && !self.resizing)
        });
        if draw {
            let (width, height) = crate::backdrop::fitted(size.0, size.1);
            if width == 0 || height == 0 {
                return None;
            }
            let rgba = move || {
                let (_, _, rgba) = chosen.draw(width, height).expect("a size with room");
                rgba
            };
            *kept = Some((
                (size, chosen),
                crate::backdrop_view::BackdropPicture::new(width, height, rgba, chosen.plain()),
            ));
        }
        kept.as_ref().map(|(_, picture)| picture.clone())
    }
}

#[cfg(test)]
mod tests;
