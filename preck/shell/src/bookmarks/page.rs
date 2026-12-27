// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The bookmarks, and the page that shows them as a machine that takes one key at a time (rules
//! BK5 to BK8 of `docs/design/ux/bookmarks.md`). It knows nothing of Iced or of the engine, so
//! the page test needs neither: it presses the keys the window passes on and reads what the
//! window would draw ([`super::describe`]).
//!
//! The window holds one of these from the start, whether or not a tab shows the page: it is what
//! the star, the command and the address field's suggestions ask.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use unicode_segmentation::UnicodeSegmentation;

use super::model::{Bookmarks, Item, Path, Removed, can_keep, name_for};
use crate::strings::bookmarks as words;

/// A place the keyboard can be on the page.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Stop {
    Search,
    NewFolder,
    /// The buttons that open the form of import and of export (rule BK13).
    Import,
    Export,
    /// The fields and buttons of that form: where the file is, the button that does it, and the
    /// one that leaves the form.
    File,
    /// The button of the form of import that opens the system's file window (rule BK13): the
    /// place that is chosen there is put in the field.
    Choose,
    Go,
    Leave,
    /// The button that takes back the last deletion.
    Undo,
    /// The row of a kept page or of a folder: pressing it opens the page, or opens and closes
    /// the folder in place.
    Open(Path),
    /// The three dots of a row, which open its menu.
    More(Path),
    /// The two entries of that menu.
    Edit(Path),
    Delete(Path),
    /// The fields and buttons of the form that edits a row.
    Name,
    Address,
    Folder,
    Save,
    Cancel,
}

/// The keys the page takes. Text arrives through [`Page::text`] and [`Page::backspace`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Tab,
    ShiftTab,
    Space,
    Enter,
    Escape,
    Up,
    Down,
}

/// How the page is opened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OpenAt {
    /// From the menu, the command or the address field: on the search field.
    Top,
    /// From the star of a page that is kept (rule BK3): with the edit form of that bookmark open.
    Edit(Path),
    /// From the welcome page, which asked to bring bookmarks in from a file: with the form of
    /// import open.
    Import,
}

/// What happened when a page was kept.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Kept {
    /// It is new, and kept at this place.
    New(Path),
    /// It was kept already, at this place. Nothing was added (rule BK3).
    Already(Path),
    /// It is not a page that is kept (rule BK4).
    Refused,
}

/// The form of an open edit (rule BK6).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Editing {
    pub path: Path,
    pub name: String,
    pub address: String,
    /// The folder it will be in: the top is the empty path.
    pub folder: Path,
    /// It will be in the bookmarks bar, whose folder is not made yet.
    pub to_bar: bool,
    /// Why Save refused, in words.
    pub error: Option<String>,
}

/// Which way a file goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Import,
    Export,
}

/// The form of import or of export (rule BK13): where the file is, or is to be, and why the
/// last try failed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transfer {
    pub mode: Mode,
    pub file: String,
    pub error: Option<String>,
}

/// What the page asks the window to do with a file: the place is as it was typed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Request {
    Import(String),
    Export(String),
}

/// A row of the list: where the item is, how far in it is drawn, and, for a result of a search,
/// the folders it is in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub path: Path,
    pub indent: usize,
    pub in_folders: Vec<String>,
    /// Whether it stands under "Bookmarks bar". Not said of the results of a search.
    pub bar: bool,
}

/// What a closed folder is known by. Its place changes when something before it is deleted.
type Folded = (u64, String);

#[derive(Clone, Debug)]
pub struct Page {
    /// What is kept. The one part of the page that every window of a profile shares.
    pub bookmarks: Rc<RefCell<Bookmarks>>,
    pub search: String,
    pub focus: Stop,
    pub editing: Option<Editing>,
    /// The form of import or of export, when it is open (rule BK13).
    pub transfer: Option<Transfer>,
    /// The last deletion, which Undo takes back (rule BK7).
    pub removed: Option<Removed>,
    /// The line under the heading: what was just done.
    pub line: Option<String>,
    /// Why the file could not be read, if it could not (rule BK9): nothing is kept then.
    pub unreadable: Option<String>,
    /// Whether the system's file window is open, asked for by [`Stop::Choose`] and not yet
    /// answered by [`Page::chosen`]: a second press asks for nothing more.
    pub choosing: bool,
    /// The row whose menu is open.
    pub menu: Option<Path>,
    closed: BTreeSet<Folded>,
    changed: bool,
    open: Option<String>,
    request: Option<Request>,
    choose: bool,
}

impl Page {
    pub fn new(bookmarks: Bookmarks, unreadable: Option<String>) -> Page {
        Page::over(Rc::new(RefCell::new(bookmarks)), unreadable)
    }

    /// A page of its own over bookmarks that another page may show too.
    pub fn over(bookmarks: Rc<RefCell<Bookmarks>>, unreadable: Option<String>) -> Page {
        Page {
            bookmarks,
            search: String::new(),
            focus: Stop::Search,
            editing: None,
            transfer: None,
            removed: None,
            line: None,
            unreadable,
            choosing: false,
            menu: None,
            closed: BTreeSet::new(),
            changed: false,
            open: None,
            request: None,
            choose: false,
        }
    }

    /// The page with bookmarks of its own, a copy of these. A `clone` shares them.
    #[cfg(all(test, feature = "window"))]
    pub(crate) fn copy(&self) -> Page {
        let bookmarks = Rc::new(RefCell::new(self.bookmarks.borrow().clone()));
        Page {
            bookmarks,
            ..self.clone()
        }
    }

    /// Whether anything is written: not when the file could not be read.
    pub fn can_write(&self) -> bool {
        self.unreadable.is_none()
    }

    /// Shows the page afresh, as it is when a tab goes to it.
    pub fn open(&mut self, at: OpenAt) {
        self.search.clear();
        self.editing = None;
        self.transfer = None;
        self.removed = None;
        self.line = None;
        self.menu = None;
        self.closed.clear();
        self.focus = Stop::Search;
        match at {
            OpenAt::Top => {},
            OpenAt::Edit(path) => self.start_edit(&path),
            OpenAt::Import => self.start_transfer(Mode::Import),
        }
    }

    /// The address of the page that was pressed, once.
    pub fn take_open(&mut self) -> Option<String> {
        self.open.take()
    }

    /// What the page asked of the window to do with a file, once ([`super::transfer::run`]).
    pub fn take_request(&mut self) -> Option<Request> {
        self.request.take()
    }

    /// Whether the page asked for the system's file window since the last call, once. The window
    /// opens it and answers with [`Page::chosen`], whatever the person did there.
    pub fn take_choose(&mut self) -> bool {
        std::mem::take(&mut self.choose)
    }

    /// The system's file window was closed. With a place, it is put in the field of the form and
    /// the keyboard goes to the button that imports it, so that Enter does it; the place is
    /// still there to be edited. Without one (the person closed the window, or the system has
    /// none) nothing changes: the field and what was typed in it stay.
    pub fn chosen(&mut self, place: Option<&str>) {
        self.choosing = false;
        let Some(place) = place else {
            return;
        };
        if let Some(transfer) = &mut self.transfer &&
            transfer.mode == Mode::Import
        {
            transfer.file = place.to_owned();
            transfer.error = None;
            self.focus = Stop::Go;
        }
    }

    /// Whether the bookmarks changed since this was last asked, so that they are written.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Keeps a page (rule BK2), or says that it was kept already (rule BK3).
    pub fn keep(&mut self, title: Option<&str>, address: &str, now: u64) -> Kept {
        if !can_keep(address) {
            return Kept::Refused;
        }
        if let Some(path) = self.bookmarks.borrow().find_page(address) {
            return Kept::Already(path);
        }
        let name = name_for(title, address);
        let Some(path) = self
            .bookmarks
            .borrow_mut()
            .add_link(&[], &name, address, now)
        else {
            return Kept::Refused;
        };
        self.say(Some(words::kept(&name)));
        self.changed = true;
        Kept::New(path)
    }

    /// The path of the page that is kept at this address, if one is.
    pub fn kept_at(&self, address: &str) -> Option<Path> {
        self.bookmarks.borrow().find_page(address)
    }

    /// Whether a folder is shown open: all are, until the person closes one.
    pub fn is_open(&self, folder: &[usize]) -> bool {
        match self.bookmarks.borrow().get(folder) {
            Some(Item::Folder(folder)) => {
                !self.closed.contains(&(folder.added, folder.name.clone()))
            },
            _ => false,
        }
    }

    /// The rows of the page, in the order of reading: what is in the bookmarks bar, then the
    /// rest, each with its folder around it unless that is closed; or, with something typed in
    /// the search field, the pages found, flat (rule BK8).
    pub fn rows(&self) -> Vec<Row> {
        if !self.search.trim().is_empty() {
            return self
                .bookmarks
                .borrow()
                .search(&self.search)
                .into_iter()
                .map(|found| Row {
                    path: found.path,
                    indent: 0,
                    in_folders: found.folders,
                    bar: false,
                })
                .collect();
        }
        let bookmarks = self.bookmarks.borrow();
        let bar = bookmarks.bar();
        let mut on_bar = Vec::new();
        let mut other = Vec::new();
        // The depth of the closed folder whose contents are being passed over.
        let mut passing = None;
        for (path, depth, _) in bookmarks.walk() {
            if passing.is_some_and(|closed| depth > closed) {
                continue;
            }
            passing = None;
            let in_bar = Some(path[0]) == bar;
            // The folder of the bar is the heading, and not a row.
            if in_bar && depth == 0 {
                continue;
            }
            if matches!(bookmarks.get(&path), Some(Item::Folder(_))) && !self.is_open(&path) {
                passing = Some(depth);
            }
            let row = Row {
                indent: if in_bar { depth - 1 } else { depth },
                path,
                in_folders: Vec::new(),
                bar: in_bar,
            };
            if in_bar {
                on_bar.push(row);
            } else {
                other.push(row);
            }
        }
        on_bar.append(&mut other);
        on_bar
    }

    /// Every stop of the keyboard, in the order of Tab.
    pub fn stops(&self) -> Vec<Stop> {
        let mut stops = vec![Stop::Search, Stop::NewFolder, Stop::Import, Stop::Export];
        if let Some(transfer) = &self.transfer {
            stops.push(Stop::File);
            if transfer.mode == Mode::Import {
                stops.push(Stop::Choose);
            }
            stops.extend([Stop::Go, Stop::Leave]);
        }
        if self.removed.is_some() {
            stops.push(Stop::Undo);
        }
        for row in self.rows() {
            stops.push(Stop::Open(row.path.clone()));
            stops.push(Stop::More(row.path.clone()));
            if self.menu.as_ref() == Some(&row.path) {
                stops.extend(menu_stops(&row.path));
            }
            if let Some(editing) = &self.editing &&
                editing.path == row.path
            {
                stops.push(Stop::Name);
                if matches!(self.bookmarks.borrow().get(&row.path), Some(Item::Link(_))) {
                    stops.push(Stop::Address);
                }
                stops.extend([Stop::Folder, Stop::Save, Stop::Cancel]);
            }
        }
        stops
    }

    /// Closes the menu of a row when the keyboard is no longer on the row's dots or in the menu.
    pub fn close_menu_if_left(&mut self) {
        let Some(path) = &self.menu else {
            return;
        };
        let inside =
            self.focus == Stop::More(path.clone()) || menu_stops(path).contains(&self.focus);
        if !inside {
            self.menu = None;
        }
    }

    /// A press outside the open menu closes it and does nothing else.
    pub fn close_menu(&mut self) {
        if let Some(path) = self.menu.take() {
            self.focus = Stop::More(path);
        }
    }

    /// Puts the keyboard on a stop, or on the search field if the stop is not there.
    fn go_to(&mut self, stop: Stop) {
        self.focus = if self.stops().contains(&stop) {
            stop
        } else {
            Stop::Search
        };
    }

    /// One key. Returns whether the page used it; Escape that it did not use is the window's.
    pub fn press(&mut self, key: Key) -> bool {
        match key {
            Key::Tab | Key::ShiftTab => {
                let order = self.stops();
                let at = order
                    .iter()
                    .position(|stop| *stop == self.focus)
                    .unwrap_or(0);
                let next = if key == Key::Tab {
                    (at + 1) % order.len()
                } else {
                    (at + order.len() - 1) % order.len()
                };
                self.focus = order[next].clone();
                self.close_menu_if_left();
                true
            },
            Key::Up | Key::Down => {
                self.arrow(key == Key::Down);
                true
            },
            Key::Escape => {
                if let Some(path) = self.menu.take() {
                    self.focus = Stop::More(path);
                    true
                } else if let Some(editing) = self.editing.take() {
                    self.go_to(Stop::More(editing.path));
                    true
                } else if self.transfer.is_some() {
                    self.leave_transfer();
                    true
                } else if self.focus == Stop::Search && !self.search.is_empty() {
                    self.search.clear();
                    true
                } else {
                    false
                }
            },
            Key::Enter => match self.focus.clone() {
                Stop::Search => true,
                Stop::Name | Stop::Address => {
                    self.save();
                    true
                },
                Stop::File => {
                    self.submit_transfer();
                    true
                },
                stop => {
                    self.activate(stop);
                    true
                },
            },
            Key::Space => match self.focus.clone() {
                Stop::Search | Stop::Name | Stop::Address | Stop::File => {
                    self.text(" ");
                    true
                },
                stop => {
                    self.activate(stop);
                    true
                },
            },
        }
    }

    /// Up and Down move between the rows, and from the search field to the first of them; in an
    /// open menu, between its entries.
    fn arrow(&mut self, down: bool) {
        if let Some(path) = &self.menu {
            let entries = menu_stops(path);
            if let Some(at) = entries.iter().position(|stop| *stop == self.focus) {
                let next = if down {
                    (at + 1).min(entries.len() - 1)
                } else {
                    at.saturating_sub(1)
                };
                self.focus = entries[next].clone();
                return;
            }
        }
        let opens: Vec<Stop> = self
            .stops()
            .into_iter()
            .filter(|stop| matches!(stop, Stop::Open(_)))
            .collect();
        let at = opens.iter().position(|stop| *stop == self.focus);
        let next = match (at, down) {
            (Some(at), true) => opens.get(at + 1).cloned(),
            (Some(0), false) => Some(Stop::Search),
            (Some(at), false) => opens.get(at - 1).cloned(),
            (None, true) if matches!(self.focus, Stop::Search | Stop::NewFolder) => {
                opens.first().cloned()
            },
            _ => None,
        };
        if let Some(stop) = next {
            self.focus = stop;
            self.close_menu_if_left();
        }
    }

    /// Text typed with the keyboard on a field. Control characters are dropped.
    pub fn text(&mut self, typed: &str) {
        let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
        if typed.is_empty() {
            return;
        }
        match self.focus {
            Stop::Search => {
                self.search.push_str(&typed);
                self.menu = None;
                // The form that was open is not among the results any more, perhaps.
                self.editing = None;
            },
            Stop::Name => {
                if let Some(editing) = &mut self.editing {
                    editing.name.push_str(&typed);
                    editing.error = None;
                }
            },
            Stop::Address => {
                if let Some(editing) = &mut self.editing {
                    editing.address.push_str(&typed);
                    editing.error = None;
                }
            },
            Stop::File => {
                if let Some(transfer) = &mut self.transfer {
                    transfer.file.push_str(&typed);
                    transfer.error = None;
                }
            },
            _ => {},
        }
    }

    /// Backspace in a field: takes away the last character as a person sees it.
    pub fn backspace(&mut self) {
        let field = match self.focus {
            Stop::Search => Some(&mut self.search),
            Stop::Name => self.editing.as_mut().map(|editing| &mut editing.name),
            Stop::Address => self.editing.as_mut().map(|editing| &mut editing.address),
            Stop::File => self.transfer.as_mut().map(|transfer| &mut transfer.file),
            _ => None,
        };
        if let Some(field) = field &&
            let Some((start, _)) = field.grapheme_indices(true).next_back()
        {
            field.truncate(start);
        }
    }

    /// A click, or a press on a control of the interface: the keyboard goes to the stop, and a
    /// button is pressed.
    pub fn click(&mut self, stop: Stop) {
        if !self.stops().contains(&stop) {
            return;
        }
        self.focus = stop.clone();
        self.activate(stop);
        self.close_menu_if_left();
    }

    /// Presses the stop: nothing for a field.
    fn activate(&mut self, stop: Stop) {
        match stop {
            Stop::Search | Stop::Name | Stop::Address | Stop::File => {},
            Stop::NewFolder => self.new_folder(),
            Stop::Import => self.start_transfer(Mode::Import),
            Stop::Export => self.start_transfer(Mode::Export),
            Stop::Choose => {
                if !self.choosing {
                    self.choosing = true;
                    self.choose = true;
                }
            },
            Stop::Go => self.submit_transfer(),
            Stop::Leave => self.leave_transfer(),
            Stop::Undo => self.undo(),
            Stop::Open(path) => match self.bookmarks.borrow().get(&path) {
                Some(Item::Link(link)) => self.open = Some(link.url.clone()),
                Some(Item::Folder(folder)) => {
                    let folded = (folder.added, folder.name.clone());
                    if !self.closed.remove(&folded) {
                        self.closed.insert(folded);
                        // A form inside it would be out of sight.
                        if self.editing.as_ref().is_some_and(|editing| {
                            editing.path != path && editing.path.starts_with(&path)
                        }) {
                            self.editing = None;
                        }
                    }
                },
                None => {},
            },
            Stop::More(path) => {
                if self.menu.take().as_ref() != Some(&path) {
                    self.focus = Stop::Edit(path.clone());
                    self.menu = Some(path);
                }
            },
            Stop::Edit(path) => {
                self.menu = None;
                self.start_edit(&path);
            },
            Stop::Delete(path) => {
                self.menu = None;
                self.delete(&path);
            },
            Stop::Folder => self.next_folder(),
            Stop::Save => self.save(),
            Stop::Cancel => {
                if let Some(editing) = self.editing.take() {
                    self.go_to(Stop::More(editing.path));
                }
            },
        }
    }

    /// Puts other words in the line under the page, or takes it away. "Undo" stands beside
    /// the line of a deletion and is drawn only with it, so it goes too.
    fn say(&mut self, line: Option<String>) {
        self.line = line;
        self.removed = None;
    }

    /// Opens the folders round an item.
    fn open_round(&mut self, path: &[usize]) {
        for end in 1..path.len() {
            if let Some(Item::Folder(folder)) = self.bookmarks.borrow().get(&path[..end]) {
                self.closed.remove(&(folder.added, folder.name.clone()));
            }
        }
    }

    /// Opens the form of an item (rule BK6).
    pub fn start_edit(&mut self, path: &[usize]) {
        let Some((name, address)) = self.bookmarks.borrow().get(path).map(|item| match item {
            Item::Link(link) => (link.title.clone(), link.url.clone()),
            Item::Folder(folder) => (folder.name.clone(), String::new()),
        }) else {
            return;
        };
        // So that the form is seen.
        self.open_round(path);
        self.transfer = None;
        self.menu = None;
        self.editing = Some(Editing {
            path: path.to_vec(),
            name,
            address,
            folder: path[..path.len() - 1].to_vec(),
            to_bar: false,
            error: None,
        });
        // A result of a search is shown flat, so the form is where the row is.
        self.go_to(Stop::Name);
    }

    /// Opens the form of import or of export (rule BK13). Import is refused while the file of
    /// bookmarks cannot be read, because nothing would be kept; export is refused when there is
    /// nothing to export.
    fn start_transfer(&mut self, mode: Mode) {
        if self.transfer.as_ref().is_some_and(|open| open.mode == mode) {
            self.focus = Stop::File;
            return;
        }
        let refused = match mode {
            Mode::Import if !self.can_write() => Some(words::CANNOT_IMPORT),
            Mode::Export if self.bookmarks.borrow().is_empty() => Some(words::NOTHING_TO_EXPORT),
            _ => None,
        };
        if let Some(why) = refused {
            self.transfer = None;
            self.say(Some(why.to_owned()));
            return;
        }
        let file = match mode {
            Mode::Import => String::new(),
            Mode::Export => super::transfer::default_export_path().display().to_string(),
        };
        self.editing = None;
        self.menu = None;
        self.say(None);
        self.transfer = Some(Transfer {
            mode,
            file,
            error: None,
        });
        self.focus = Stop::File;
    }

    /// Leaves the form of import or of export, with the keyboard on the button that opened it.
    fn leave_transfer(&mut self) {
        if let Some(transfer) = self.transfer.take() {
            self.go_to(match transfer.mode {
                Mode::Import => Stop::Import,
                Mode::Export => Stop::Export,
            });
        }
    }

    /// Asks for the file to be read or written; [`super::transfer::run`] does it.
    fn submit_transfer(&mut self) {
        let Some(transfer) = &self.transfer else {
            return;
        };
        self.request = Some(match transfer.mode {
            Mode::Import => Request::Import(transfer.file.clone()),
            Mode::Export => Request::Export(transfer.file.clone()),
        });
    }

    /// The file could not be used: the form stays, with the reason (rule BK13).
    pub fn transfer_failed(&mut self, why: &str) {
        if let Some(transfer) = &mut self.transfer {
            transfer.error = Some(why.to_owned());
        }
    }

    /// A file was read: what is in it is put at the end of the top level in a folder of its
    /// own, which is never merged into what is kept, so that Delete and Undo take it back.
    pub fn imported(&mut self, folder: Item, links: usize, skipped: usize) {
        let name = folder.name().to_owned();
        let path = {
            let mut bookmarks = self.bookmarks.borrow_mut();
            bookmarks.items.push(folder);
            vec![bookmarks.items.len() - 1]
        };
        self.transfer = None;
        self.search.clear();
        self.removed = None;
        self.changed = true;
        self.line = Some(words::imported(links, &name, skipped));
        self.menu = None;
        self.go_to(Stop::More(path));
    }

    /// The bookmarks were written to a file.
    pub fn exported(&mut self, place: &str) {
        self.transfer = None;
        let count = self.bookmarks.borrow().count();
        self.say(Some(words::exported(count, place)));
        self.go_to(Stop::Export);
    }

    fn new_folder(&mut self) {
        let Some(path) =
            self.bookmarks
                .borrow_mut()
                .add_folder(&[], words::NEW_FOLDER_NAME, super::now())
        else {
            return;
        };
        self.search.clear();
        self.changed = true;
        self.say(None);
        self.start_edit(&path);
    }

    fn delete(&mut self, path: &[usize]) {
        let Some((name, with)) = self.bookmarks.borrow().get(path).map(|item| {
            let with = matches!(item, Item::Folder(_)).then(|| item.links());
            (item.name().to_owned(), with)
        }) else {
            return;
        };
        let Some(removed) = self.bookmarks.borrow_mut().remove(path) else {
            return;
        };
        self.removed = Some(removed);
        self.line = Some(words::deleted(&name, with));
        self.editing = None;
        self.changed = true;
        self.go_to(Stop::Undo);
    }

    fn undo(&mut self) {
        let Some(removed) = self.removed.take() else {
            return;
        };
        let path = self.bookmarks.borrow_mut().restore(removed);
        self.line = None;
        self.menu = None;
        self.changed = true;
        self.open_round(&path);
        // With a search going, the item may not be among the results: the keyboard is then on
        // the search field.
        self.go_to(Stop::More(path));
    }

    /// The places the open form can put its item in: the top ("Other bookmarks"), the
    /// bookmarks bar, and every folder that is not the item itself or inside it. The second
    /// value says the bar before its folder is made.
    fn folder_choices(&self, editing: &Editing) -> Vec<(Path, bool)> {
        let bookmarks = self.bookmarks.borrow();
        let bar = bookmarks.bar();
        let mut choices = vec![(Vec::new(), false)];
        choices.push(match bar {
            Some(at) => (vec![at], false),
            None => (Vec::new(), true),
        });
        for (path, _) in bookmarks.folders() {
            if !path.starts_with(&editing.path) && !(path.len() == 1 && Some(path[0]) == bar) {
                choices.push((path, false));
            }
        }
        choices
    }

    /// The folder button of the form goes to the next place (rule BK6).
    fn next_folder(&mut self) {
        let Some(editing) = self.editing.clone() else {
            return;
        };
        let choices = self.folder_choices(&editing);
        let at = choices
            .iter()
            .position(|(path, bar)| *path == editing.folder && *bar == editing.to_bar)
            .unwrap_or(0);
        if let Some(editing) = &mut self.editing {
            let (path, bar) = choices[(at + 1) % choices.len()].clone();
            editing.folder = path;
            editing.to_bar = bar;
        }
    }

    /// What the folder button says: the names of the folders on the way to the chosen one, and
    /// its own.
    pub fn folder_names(&self, editing: &Editing) -> Vec<String> {
        if editing.to_bar {
            vec![words::BAR.to_owned()]
        } else {
            self.bookmarks.borrow().folder_path_names(&editing.folder)
        }
    }

    /// Saves the form (rule BK6): the name, the address of a page, and the folder.
    fn save(&mut self) {
        let Some(editing) = self.editing.clone() else {
            return;
        };
        let name = editing.name.trim().to_owned();
        let refuse = |page: &mut Page, why: &str| {
            if let Some(open) = &mut page.editing {
                open.error = Some(why.to_owned());
            }
        };
        if name.is_empty() {
            refuse(self, words::NO_NAME);
            return;
        }
        let is_link = matches!(
            self.bookmarks.borrow().get(&editing.path),
            Some(Item::Link(_))
        );
        if is_link && !can_keep(&editing.address) {
            refuse(self, words::REFUSED);
            return;
        }
        match self.bookmarks.borrow_mut().get_mut(&editing.path) {
            Some(Item::Link(link)) => {
                link.title = name;
                link.url = editing.address.trim().to_owned();
            },
            Some(Item::Folder(folder)) => folder.name = name,
            None => return,
        }
        let mut path = editing.path.clone();
        let folder = if editing.to_bar {
            self.bookmarks
                .borrow_mut()
                .ensure_bar(words::BAR, super::now())
        } else {
            editing.folder
        };
        if folder != path[..path.len() - 1] &&
            let Some(moved) = self.bookmarks.borrow_mut().move_to(&path, &folder)
        {
            path = moved;
        }
        self.editing = None;
        self.say(None);
        self.changed = true;
        // The row is shown, also where its folder was closed.
        self.open_round(&path);
        self.go_to(Stop::More(path));
    }
}

/// The entries of the menu of a row, in their order.
fn menu_stops(path: &[usize]) -> [Stop; 2] {
    [Stop::Edit(path.to_vec()), Stop::Delete(path.to_vec())]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add_link(&[], "The Rust Book", "https://doc.rust-lang.org/book/", 1);
        let folder = bookmarks.add_folder(&[], "Reading", 2).unwrap();
        bookmarks.add_link(&folder, "Example Domain", "https://example.org/", 3);
        Page::new(bookmarks, None)
    }

    fn type_into(page: &mut Page, text: &str) {
        for c in text.chars() {
            page.text(&c.to_string());
        }
    }

    /// "Edit" and "Delete" are in the menu of the row's dots.
    fn choose(page: &mut Page, stop: Stop) {
        if let Stop::Edit(path) | Stop::Delete(path) = &stop {
            page.click(Stop::More(path.clone()));
        }
        page.click(stop);
    }

    fn tab_to(page: &mut Page, stop: Stop) {
        for _ in 0..40 {
            if page.focus == stop {
                return;
            }
            page.press(Key::Tab);
        }
        panic!("Tab never reached {stop:?}, it is on {:?}", page.focus);
    }

    #[test]
    fn a_page_is_kept_once_and_named_by_its_title_or_its_address() {
        let mut page = Page::new(Bookmarks::default(), None);
        assert_eq!(
            page.keep(Some("A page"), "https://a.test/x", 5),
            Kept::New(vec![0])
        );
        assert!(page.take_changed());
        assert_eq!(page.line.as_deref(), Some("Bookmark kept: A page"));
        assert_eq!(
            page.keep(Some("Other"), "https://a.test/x#part", 6),
            Kept::Already(vec![0])
        );
        assert!(!page.take_changed());
        assert_eq!(page.keep(None, "https://b.test/", 7), Kept::New(vec![1]));
        assert_eq!(
            page.bookmarks.borrow().get(&[1]).map(Item::name),
            Some("https://b.test/")
        );
        assert_eq!(page.keep(Some("x"), "about:blank", 8), Kept::Refused);
    }

    #[test]
    fn tab_goes_round_the_stops_and_the_name_of_a_page_opens_it() {
        let mut page = page();
        assert_eq!(page.focus, Stop::Search);
        let stops = page.stops();
        assert_eq!(stops[..2], [Stop::Search, Stop::NewFolder]);
        // Every row has its stop, a folder's too.
        assert!(stops.contains(&Stop::Open(vec![0])));
        assert!(stops.contains(&Stop::Open(vec![1])));
        assert!(stops.contains(&Stop::Open(vec![1, 0])));
        page.press(Key::ShiftTab);
        assert_eq!(page.focus, stops.last().cloned().unwrap());
        tab_to(&mut page, Stop::Open(vec![1, 0]));
        assert!(page.press(Key::Enter));
        assert_eq!(page.take_open().as_deref(), Some("https://example.org/"));
        assert_eq!(page.take_open(), None);
    }

    #[test]
    fn up_and_down_go_from_name_to_name() {
        let mut page = page();
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::Open(vec![0]));
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::Open(vec![1]));
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::Open(vec![1, 0]));
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::Open(vec![1, 0]));
        page.press(Key::Up);
        page.press(Key::Up);
        page.press(Key::Up);
        assert_eq!(page.focus, Stop::Search);
    }

    #[test]
    fn typing_in_the_search_field_finds_pages_and_escape_clears_it() {
        let mut page = page();
        type_into(&mut page, "exam xyz");
        assert!(page.rows().is_empty());
        page.backspace();
        page.backspace();
        page.backspace();
        type_into(&mut page, "domain");
        assert_eq!(page.search, "exam domain");
        let rows = page.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, vec![1, 0]);
        assert_eq!(rows[0].in_folders, ["Reading"]);
        assert!(page.press(Key::Escape));
        assert_eq!(page.search, "");
        // Escape with nothing to do is the window's.
        assert!(!page.press(Key::Escape));
    }

    #[test]
    fn editing_a_name_and_an_address_is_kept_and_a_bad_address_is_refused() {
        let mut page = page();
        choose(&mut page, Stop::Edit(vec![0]));
        assert_eq!(page.focus, Stop::Name);
        // Backspace takes whole characters.
        for _ in 0.."The Rust Book".chars().count() {
            page.backspace();
        }
        type_into(&mut page, "Rust, the book");
        page.press(Key::Tab);
        assert_eq!(page.focus, Stop::Address);
        for _ in 0..40 {
            page.backspace();
        }
        type_into(&mut page, "ftp://example.org/");
        page.press(Key::Enter);
        // The form stays, with the reason.
        assert_eq!(
            page.editing.as_ref().and_then(|e| e.error.as_deref()),
            Some(words::REFUSED)
        );
        for _ in 0..40 {
            page.backspace();
        }
        type_into(&mut page, "https://doc.rust-lang.org/book/ch01-00.html");
        assert_eq!(page.editing.as_ref().unwrap().error, None);
        page.press(Key::Enter);
        assert!(page.editing.is_none());
        assert_eq!(page.focus, Stop::More(vec![0]));
        assert!(page.take_changed());
        let bookmarks = page.bookmarks.borrow().clone();
        let Some(Item::Link(link)) = bookmarks.get(&[0]) else {
            panic!("a link");
        };
        assert_eq!(link.title, "Rust, the book");
        assert_eq!(link.url, "https://doc.rust-lang.org/book/ch01-00.html");
    }

    #[test]
    fn an_empty_name_is_refused_and_escape_leaves_the_form() {
        let mut page = page();
        choose(&mut page, Stop::Edit(vec![0]));
        for _ in 0..40 {
            page.backspace();
        }
        page.press(Key::Enter);
        assert_eq!(
            page.editing.as_ref().and_then(|e| e.error.as_deref()),
            Some(words::NO_NAME)
        );
        assert!(page.press(Key::Escape));
        assert!(page.editing.is_none());
        assert_eq!(page.focus, Stop::More(vec![0]));
        assert!(!page.take_changed());
        assert_eq!(
            page.bookmarks.borrow().get(&[0]).map(Item::name),
            Some("The Rust Book")
        );
    }

    #[test]
    fn the_folder_button_moves_a_page_and_never_a_folder_into_itself() {
        let mut page = page();
        choose(&mut page, Stop::Edit(vec![0]));
        tab_to(&mut page, Stop::Folder);
        // The top is where it is; the next places are the bar, then "Reading".
        page.press(Key::Enter);
        assert!(page.editing.as_ref().unwrap().to_bar);
        page.press(Key::Enter);
        assert!(!page.editing.as_ref().unwrap().to_bar);
        assert_eq!(page.editing.as_ref().unwrap().folder, vec![1]);
        page.press(Key::Tab);
        assert_eq!(page.focus, Stop::Save);
        page.press(Key::Enter);
        assert_eq!(page.bookmarks.borrow().items.len(), 1);
        let bookmarks = page.bookmarks.borrow().clone();
        let Some(Item::Folder(folder)) = bookmarks.get(&[0]) else {
            panic!("the folder is first now");
        };
        assert_eq!(folder.items.len(), 2);
        assert_eq!(page.focus, Stop::More(vec![0, 1]));
        // The folder's own form offers the top and the bar only.
        choose(&mut page, Stop::Edit(vec![0]));
        tab_to(&mut page, Stop::Folder);
        page.press(Key::Enter);
        assert!(page.editing.as_ref().unwrap().to_bar);
        page.press(Key::Enter);
        assert!(!page.editing.as_ref().unwrap().to_bar);
        assert_eq!(page.editing.as_ref().unwrap().folder, Vec::<usize>::new());
    }

    #[test]
    fn delete_takes_it_away_at_once_and_undo_puts_it_back() {
        let mut page = page();
        choose(&mut page, Stop::Delete(vec![1, 0]));
        assert_eq!(page.bookmarks.borrow().count(), 1);
        assert_eq!(page.line.as_deref(), Some("Deleted: Example Domain"));
        assert_eq!(page.focus, Stop::Undo);
        assert!(page.take_changed());
        page.press(Key::Enter);
        assert_eq!(page.bookmarks.borrow().count(), 2);
        assert_eq!(page.line, None);
        assert_eq!(page.focus, Stop::More(vec![1, 0]));
        // A folder takes its pages with it, and says how many.
        choose(&mut page, Stop::Delete(vec![1]));
        assert_eq!(
            page.line.as_deref(),
            Some("Deleted: Reading and 1 bookmark")
        );
        assert_eq!(page.bookmarks.borrow().count(), 1);
        page.click(Stop::Undo);
        assert_eq!(page.bookmarks.borrow().count(), 2);
    }

    #[test]
    fn a_new_folder_opens_its_form_and_leaving_the_page_forgets_the_line() {
        let mut page = page();
        page.click(Stop::NewFolder);
        assert_eq!(page.focus, Stop::Name);
        assert_eq!(page.bookmarks.borrow().items.len(), 3);
        for _ in 0..20 {
            page.backspace();
        }
        type_into(&mut page, "Later");
        page.press(Key::Enter);
        assert_eq!(
            page.bookmarks.borrow().get(&[2]).map(Item::name),
            Some("Later")
        );
        choose(&mut page, Stop::Delete(vec![2]));
        assert!(page.removed.is_some());
        page.open(OpenAt::Top);
        assert!(page.removed.is_none() && page.line.is_none());
        assert_eq!(page.focus, Stop::Search);
        // Opened from the star: the form of that bookmark is open (rule BK3).
        page.open(OpenAt::Edit(vec![0]));
        assert_eq!(page.focus, Stop::Name);
        assert_eq!(page.editing.as_ref().unwrap().name, "The Rust Book");
    }

    fn paths(page: &Page) -> Vec<Path> {
        page.rows().into_iter().map(|row| row.path).collect()
    }

    #[test]
    fn the_dots_open_a_menu_and_leaving_it_closes_it() {
        let mut page = page();
        assert!(!page.stops().contains(&Stop::Edit(vec![0])));
        page.click(Stop::More(vec![0]));
        assert_eq!(page.menu, Some(vec![0]));
        assert_eq!(page.focus, Stop::Edit(vec![0]));
        // Up and Down stay in the menu.
        page.press(Key::Down);
        page.press(Key::Down);
        assert_eq!(page.focus, Stop::Delete(vec![0]));
        page.press(Key::Up);
        page.press(Key::Up);
        assert_eq!(page.focus, Stop::Edit(vec![0]));
        assert!(page.press(Key::Escape));
        assert_eq!(
            (page.menu.clone(), page.focus.clone()),
            (None, Stop::More(vec![0]))
        );
        // The dots again close it.
        page.click(Stop::More(vec![0]));
        page.click(Stop::More(vec![0]));
        assert_eq!(page.menu, None);
        // Tab: on the dots the menu stays, past them it goes.
        page.click(Stop::More(vec![0]));
        page.press(Key::ShiftTab);
        assert_eq!(page.focus, Stop::More(vec![0]));
        assert_eq!(page.menu, Some(vec![0]));
        page.press(Key::ShiftTab);
        assert_eq!(page.menu, None);
        // A press elsewhere on the page, typing in the search field, and a press outside.
        page.click(Stop::More(vec![0]));
        page.click(Stop::Search);
        assert_eq!(page.menu, None);
        page.click(Stop::More(vec![0]));
        page.focus = Stop::Search;
        page.text("r");
        assert_eq!(page.menu, None);
        page.backspace();
        page.click(Stop::More(vec![0]));
        page.close_menu();
        assert_eq!(
            (page.menu.clone(), page.focus.clone()),
            (None, Stop::More(vec![0]))
        );
        // A page shown afresh has no menu open.
        page.click(Stop::More(vec![0]));
        page.open(OpenAt::Top);
        assert_eq!(page.menu, None);
    }

    #[test]
    fn a_folder_closes_and_opens_in_place() {
        let mut page = page();
        assert_eq!(paths(&page), [vec![0], vec![1], vec![1, 0]]);
        page.click(Stop::Open(vec![1]));
        assert!(!page.is_open(&[1]));
        assert_eq!(paths(&page), [vec![0], vec![1]]);
        assert!(page.take_open().is_none() && !page.take_changed());
        // It stays closed when something before it is deleted.
        choose(&mut page, Stop::Delete(vec![0]));
        assert!(!page.is_open(&[0]));
        page.click(Stop::Undo);
        page.click(Stop::Open(vec![1]));
        assert_eq!(paths(&page).len(), 3);
        // A search finds what a closed folder holds, and editing it opens the folder.
        page.click(Stop::Open(vec![1]));
        page.open(OpenAt::Edit(vec![1, 0]));
        assert!(page.is_open(&[1]));
        assert_eq!(page.focus, Stop::Name);
        // Closing the folder takes the form inside it along.
        page.click(Stop::Open(vec![1]));
        assert!(page.editing.is_none());
    }

    #[test]
    fn the_folder_button_offers_the_bar_and_what_is_put_there_comes_first() {
        let mut page = page();
        assert!(page.rows().iter().all(|row| !row.bar));
        choose(&mut page, Stop::Edit(vec![0]));
        tab_to(&mut page, Stop::Folder);
        let label = |page: &Page| page.folder_names(page.editing.as_ref().unwrap());
        assert!(label(&page).is_empty(), "the top, which is Other bookmarks");
        page.press(Key::Enter);
        assert_eq!(label(&page), [words::BAR]);
        // Choosing it makes nothing: only "Save" does.
        assert_eq!(page.bookmarks.borrow().bar(), None);
        page.press(Key::Tab);
        page.press(Key::Enter);
        let bar = page
            .bookmarks
            .borrow()
            .bar()
            .expect("the folder of the bar");
        assert_eq!(page.focus, Stop::More(vec![bar, 0]));
        let rows = page.rows();
        assert_eq!(rows[0].path, vec![bar, 0]);
        assert_eq!((rows[0].bar, rows[0].indent), (true, 0));
        assert!(rows[1..].iter().all(|row| !row.bar));
        // The folder itself is no row, and the form names it once among the places.
        assert!(!page.stops().contains(&Stop::Open(vec![bar])));
        choose(&mut page, Stop::Edit(vec![bar, 0]));
        tab_to(&mut page, Stop::Folder);
        let mut places = vec![label(&page)];
        for _ in 0..2 {
            page.press(Key::Enter);
            places.push(label(&page));
        }
        assert_eq!(
            places,
            [
                vec![words::BAR.to_owned()],
                vec!["Reading".to_owned()],
                Vec::new()
            ]
        );
        page.press(Key::Tab);
        page.press(Key::Enter);
        assert!(page.rows().iter().all(|row| !row.bar));
        assert_eq!(page.bookmarks.borrow().count(), 2);
    }

    #[test]
    fn undo_goes_with_the_line_of_the_deletion() {
        // Each way to take the line away or to put other words there, after a deletion.
        type Way = fn(&mut Page);
        let ways: [(&str, Way); 6] = [
            ("import", |page| page.click(Stop::Import)),
            ("export", |page| page.click(Stop::Export)),
            ("save", |page| {
                choose(page, Stop::Edit(vec![0]));
                page.click(Stop::Save);
            }),
            ("exported", |page| page.exported("/tmp/bookmarks.html")),
            ("kept", |page| {
                page.keep(Some("New"), "https://example.net/", 4);
            }),
            ("new folder", |page| page.click(Stop::NewFolder)),
        ];
        for (name, way) in ways {
            let mut page = page();
            choose(&mut page, Stop::Delete(vec![1, 0]));
            assert!(page.stops().contains(&Stop::Undo), "{name}");
            way(&mut page);
            assert!(!page.stops().contains(&Stop::Undo), "{name}");
        }
        // The refusals of import and of export say why in the same line.
        let mut unreadable = Page::over(page().bookmarks, Some("it is damaged".to_owned()));
        choose(&mut unreadable, Stop::Delete(vec![0]));
        unreadable.click(Stop::Import);
        assert_eq!(unreadable.line.as_deref(), Some(words::CANNOT_IMPORT));
        assert!(!unreadable.stops().contains(&Stop::Undo));
        let mut emptied = page();
        choose(&mut emptied, Stop::Delete(vec![1]));
        choose(&mut emptied, Stop::Delete(vec![0]));
        emptied.click(Stop::Export);
        assert_eq!(emptied.line.as_deref(), Some(words::NOTHING_TO_EXPORT));
        assert!(!emptied.stops().contains(&Stop::Undo));
    }

    #[test]
    fn saving_into_a_closed_folder_and_undo_in_one_show_the_row() {
        let mut page = page();
        choose(&mut page, Stop::Delete(vec![1, 0]));
        page.click(Stop::Open(vec![1]));
        page.click(Stop::Undo);
        assert!(page.is_open(&[1]));
        assert_eq!(page.focus, Stop::More(vec![1, 0]));
        page.click(Stop::Open(vec![1]));
        choose(&mut page, Stop::Edit(vec![0]));
        tab_to(&mut page, Stop::Folder);
        // The top, the bar, then "Reading".
        page.press(Key::Enter);
        page.press(Key::Enter);
        page.click(Stop::Save);
        assert!(page.is_open(&[0]));
        assert_eq!(page.focus, Stop::More(vec![0, 1]));
    }

    #[test]
    fn a_page_that_could_not_be_read_is_not_written() {
        let page = Page::new(Bookmarks::default(), Some("it is damaged".to_owned()));
        assert!(!page.can_write());
    }
}
