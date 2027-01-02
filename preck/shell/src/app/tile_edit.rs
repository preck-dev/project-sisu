// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the window does with "Add a site", the menu of a tile, "Undo" and dragging
//! (`sites/edit.rs`), with the pointer and with the keyboard.

use super::*;
use crate::new_tab_view::field_id;
use crate::sites::Sites;
use crate::sites::edit::{Control, Edit, Panel, Said};

impl App {
    /// Whether the new tab page with its tiles is shown. A private window's has none.
    fn shows_tiles(&self) -> bool {
        !self.kind.is_private() && self.tabs.active().content == Content::Start(StartPage::NewTab)
    }

    /// The controls of the row of tiles and of what is open under it.
    pub(super) fn tile_controls(&self) -> Vec<Control> {
        if !self.shows_tiles() {
            return Vec::new();
        }
        self.tile_edit
            .controls(self.sites.borrow().sites(), &self.tiles)
    }

    /// Changes what the profile keeps and what is open, together.
    fn change_tiles(&mut self, change: impl FnOnce(&mut Edit, &mut Sites, &[Tile])) {
        let (edit, tiles) = (&mut self.tile_edit, &self.tiles);
        let ((), written) = self
            .sites
            .borrow_mut()
            .edit(|sites| change(edit, sites, tiles));
        say_if_not_written(written);
        self.refresh_tiles();
    }

    /// Gives the keyboard to the first of these controls that is there.
    fn focus_tiles(&mut self, wanted: &[Control]) -> Task<Message> {
        let controls = self.tile_controls();
        let index = wanted
            .iter()
            .find_map(|wanted| controls.iter().position(|control| control == wanted));
        self.set_focus(index.map_or(Focus::Page, Focus::Stop))
    }

    fn tile_at(&self, address: &str) -> Option<Control> {
        self.tiles
            .iter()
            .position(|tile| tile.address == address)
            .map(Control::Tile)
    }

    fn open_tile_menu(&mut self, index: usize) -> Task<Message> {
        let Some(tile) = self.tiles.get(index) else {
            return Task::none();
        };
        self.tile_edit.open_menu(tile);
        match self.tile_controls().first().copied() {
            Some(first) => self.focus_tiles(&[first]),
            None => Task::none(),
        }
    }

    /// Closes the menu or the form, and gives the keyboard back to where it was opened from.
    fn close_tile_panel(&mut self) -> Task<Message> {
        let from = match self.tile_edit.panel.take() {
            Some(
                Panel::Menu { address } |
                Panel::Form {
                    of: Some(address), ..
                },
            ) => self.tile_at(&address),
            Some(Panel::Form { of: None, .. }) | None => None,
        };
        self.focus_tiles(&[from.unwrap_or(Control::Add), Control::Add])
    }

    fn save_tile(&mut self) -> Task<Message> {
        let before = match &self.tile_edit.panel {
            Some(Panel::Form { of, .. }) => of.clone(),
            _ => return Task::none(),
        };
        let place = before.and_then(|of| self.sites.borrow().sites().place_of(&of));
        self.change_tiles(|edit, sites, _| {
            edit.save(sites, |typed| {
                parse_address(typed).ok().map(|url| url.to_string())
            });
        });
        if self.tile_edit.panel.is_some() {
            // Not saved: the form says why.
            return Task::none();
        }
        let changed = place.map_or(Control::Add, Control::Tile);
        self.focus_tiles(&[changed, Control::Add, Control::Tile(0)])
    }

    fn press_tile_control(&mut self, control: Control) -> Task<Message> {
        match control {
            Control::Tile(index) => self.open_site(index),
            Control::Add => {
                self.tile_edit.open_new();
                self.focus_tiles(&[Control::Name])
            },
            Control::Entry(entry) => {
                let address = match &self.tile_edit.panel {
                    Some(Panel::Menu { address }) => address.clone(),
                    _ => return Task::none(),
                };
                self.change_tiles(|edit, sites, tiles| edit.choose(entry, sites, tiles));
                let tile = self.tile_at(&address);
                let wanted = [
                    Control::Name,
                    tile.unwrap_or(Control::Undo),
                    Control::Add,
                    Control::Tile(0),
                ];
                self.focus_tiles(&wanted)
            },
            Control::Save => self.save_tile(),
            Control::Cancel => self.close_tile_panel(),
            Control::Undo => {
                self.change_tiles(|edit, sites, _| edit.undo(sites));
                self.focus_tiles(&[Control::Tile(0), Control::Add])
            },
            // A press on a field gives it the keyboard.
            Control::Name | Control::Address => self.focus_tiles(&[control]),
        }
    }

    /// Presses the control of the row with this number among the stops of the page.
    pub(super) fn activate_tile_control(&mut self, control: Control) -> Task<Message> {
        // Space in a field is a character, and Enter is taken by [`App::tile_key`].
        if control.is_field() {
            return Task::none();
        }
        self.press_tile_control(control)
    }

    /// What the pointer or a field said.
    pub(super) fn tiles_said(&mut self, said: Said) -> Task<Message> {
        match said {
            Said::Press(control) => return self.press_tile_control(control),
            Said::Down(index) => self.tile_edit.dragged = Some(index),
            Said::Up(index) => {
                let mut pressed = false;
                self.change_tiles(|edit, sites, _| pressed = edit.release(index, sites));
                if pressed {
                    return self.open_site(index);
                }
            },
            Said::Over(index) => self.tile_edit.hovered = Some(index),
            Said::Left(index) => {
                if self.tile_edit.hovered == Some(index) {
                    self.tile_edit.hovered = None;
                }
            },
            Said::Dropped => self.tile_edit.dragged = None,
            Said::Menu(index) => return self.open_tile_menu(index),
            Said::Name(text) => self.write_in_tile_field(Control::Name, text),
            Said::Address(text) => self.write_in_tile_field(Control::Address, text),
        }
        Task::none()
    }

    /// Text in a field of the form, from a person or from an assistive tool.
    pub(super) fn write_in_tile_field(&mut self, field: Control, text: String) {
        let Some(Panel::Form {
            name,
            address,
            problem,
            ..
        }) = &mut self.tile_edit.panel
        else {
            return;
        };
        match field {
            Control::Name => *name = text,
            Control::Address => *address = text,
            _ => return,
        }
        *problem = None;
        // Who types in a field has the keyboard there, also after a click into it.
        if let Some(index) = self
            .tile_controls()
            .iter()
            .position(|control| *control == field)
        {
            self.focus = Focus::Stop(index);
        }
    }

    /// What a field of the form holds; `None` for a control that is no field.
    pub(super) fn tile_field_text(&self, control: Control) -> Option<String> {
        match (&self.tile_edit.panel, control) {
            (Some(Panel::Form { name, .. }), Control::Name) => Some(name.clone()),
            (Some(Panel::Form { address, .. }), Control::Address) => Some(address.clone()),
            _ => None,
        }
    }

    /// Escape, the keys that open a menu, and Enter and Space in a field.
    pub(super) fn tile_key(&mut self, shortcut: Shortcut) -> Option<Task<Message>> {
        if !self.shows_tiles() || shortcut.ctrl || shortcut.alt {
            return None;
        }
        let here = match self.access_state().focus {
            Focus::Stop(index) => self.tile_controls().get(index).copied(),
            Focus::Page => None,
            _ => return None,
        };
        if self.tile_edit.panel.is_some() && !shortcut.shift && shortcut.key == Key::Escape {
            return Some(self.close_tile_panel());
        }
        match here {
            Some(Control::Tile(index)) if crate::tab_menu::opens(shortcut) => {
                Some(self.open_tile_menu(index))
            },
            Some(field) if field.is_field() && !shortcut.shift => match shortcut.key {
                Key::Enter => Some(self.save_tile()),
                Key::Space => Some(Task::none()),
                _ => None,
            },
            _ => None,
        }
    }

    /// The fields of the form are Iced's own, and are given the keyboard as the others are.
    pub(super) fn tile_focus_task(&self, focus: Focus) -> Option<Task<Message>> {
        let Focus::Stop(index) = focus else {
            return None;
        };
        let control = self.tile_controls().get(index).copied()?;
        control.is_field().then(|| {
            Task::batch([
                operation::focus(field_id(control)),
                operation::select_all(field_id(control)),
            ])
        })
    }

    /// What was open belongs to one tab, and a menu to a tile that is there.
    pub(super) fn settle_tile_edit(&mut self) {
        let shown = self.shows_tiles().then(|| self.tabs.active().id);
        if self.tile_edit_tab != shown {
            self.tile_edit = Edit::default();
            self.tile_edit_tab = shown;
        }
        if let Some(Panel::Menu { address }) = &self.tile_edit.panel &&
            self.tile_at(address).is_none()
        {
            self.tile_edit.panel = None;
        }
    }
}

/// A file of the tiles that cannot be written is said on the error output, without the site.
pub(super) fn say_if_not_written(written: std::io::Result<()>) {
    if let Err(error) = written {
        note!("preck-shell: the sites of the new tab page could not be written: {error}");
    }
}
