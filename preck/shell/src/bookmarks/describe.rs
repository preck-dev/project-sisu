// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the bookmarks page shows, as a flat list of items in the order of reading (section 3 of
//! `docs/design/ux/bookmarks.md`). The window draws this list (`bookmarks_view.rs`), and the
//! accessibility tree is made from it (`access.rs`), so that what is drawn and what is said to a
//! screen reader cannot differ.

use super::model::Item as Kept;
use super::page::{Mode, Page, Row, Stop};
use crate::strings::bookmarks as words;
use crate::strings::history::shown_address;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// The page: a document named "Bookmarks".
    Document,
    Heading,
    /// A heading inside a page: a day of the history.
    Subheading,
    /// A line of text that is not a control.
    Text,
    /// A line that is said without moving the keyboard.
    Status,
    Search,
    Button,
    /// A choice of one among several, and a box that is ticked or not (the form that clears
    /// browsing data, rule CL1 of `docs/design/ux/history.md`): `checked` says which.
    Radio,
    Check,
    /// The list of rows, and one row of it.
    List,
    Row,
    /// A field of the edit form.
    Field,
    /// The edit form.
    Group,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    /// How far in it is in the tree of the page.
    pub depth: u8,
    /// How far in it is drawn: the folders a row is in.
    pub indent: u8,
    pub kind: Kind,
    /// The name that a screen reader reads.
    pub name: String,
    /// The words drawn, where they are not the name ("Delete" is named "Delete: Name").
    pub label: String,
    /// The value, in words: what a field holds.
    pub value: String,
    pub description: Vec<String>,
    /// The stop of the keyboard that this item is.
    pub stop: Option<Stop>,
    /// Its place among the rows of its part, counted from one.
    pub place: Option<(usize, usize)>,
    /// Whether what a button opens is open: a folder, or the menu of a row.
    pub expanded: Option<bool>,
}

impl Item {
    fn new(depth: u8, kind: Kind, name: impl Into<String>) -> Item {
        let name = name.into();
        Item {
            depth,
            indent: 0,
            kind,
            label: name.clone(),
            name,
            value: String::new(),
            description: Vec::new(),
            stop: None,
            place: None,
            expanded: None,
        }
    }

    fn stop(mut self, stop: Stop) -> Item {
        self.stop = Some(stop);
        self
    }
}

/// Whether an item is the page's own line, which is said in the bar under the page. The reason
/// under a form and that the file cannot be read are lines too, and stand in the page.
pub fn is_said(kind: Kind, name: &str, line: Option<&str>) -> bool {
    kind == Kind::Status && line == Some(name)
}

/// The list for the page as it is now.
pub fn describe(page: &Page) -> Vec<Item> {
    let mut items = vec![
        Item::new(0, Kind::Document, words::TITLE),
        Item::new(1, Kind::Heading, words::TITLE),
        Item::new(1, Kind::Text, words::SENTENCE),
    ];
    let mut search = Item::new(1, Kind::Search, words::SEARCH_LABEL).stop(Stop::Search);
    search.value = page.search.clone();
    items.push(search);
    items.push(Item::new(1, Kind::Button, words::NEW_FOLDER).stop(Stop::NewFolder));
    items.push(Item::new(1, Kind::Button, words::IMPORT).stop(Stop::Import));
    items.push(Item::new(1, Kind::Button, words::EXPORT).stop(Stop::Export));
    if let Some(transfer) = &page.transfer {
        let importing = transfer.mode == Mode::Import;
        let (group, hint, go) = if importing {
            (words::IMPORT_GROUP, words::IMPORT_HINT, words::IMPORT_FILE)
        } else {
            (words::EXPORT_GROUP, words::EXPORT_HINT, words::EXPORT_FILE)
        };
        items.push(Item::new(1, Kind::Group, group));
        items.push(Item::new(2, Kind::Text, hint));
        let mut file = Item::new(2, Kind::Field, words::FILE_FIELD).stop(Stop::File);
        file.value = transfer.file.clone();
        items.push(file);
        if importing {
            items.push(Item::new(2, Kind::Button, words::CHOOSE_FILE).stop(Stop::Choose));
        }
        items.push(Item::new(2, Kind::Button, go).stop(Stop::Go));
        items.push(Item::new(2, Kind::Button, words::CANCEL).stop(Stop::Leave));
        if let Some(error) = &transfer.error {
            items.push(Item::new(2, Kind::Status, error.clone()));
        }
    }
    if let Some(line) = &page.line {
        items.push(Item::new(1, Kind::Status, line.clone()));
    }
    if page.removed.is_some() {
        items.push(Item::new(1, Kind::Button, words::UNDO).stop(Stop::Undo));
    }
    if let Some(why) = &page.unreadable {
        items.push(Item::new(1, Kind::Status, words::UNREADABLE));
        items.push(Item::new(1, Kind::Text, why.clone()));
    }
    let rows = page.rows();
    if rows.is_empty() {
        let sentence = if page.search.trim().is_empty() {
            words::EMPTY
        } else {
            words::NO_MATCH
        };
        items.push(Item::new(1, Kind::Text, sentence));
        return items;
    }
    let searching = !page.search.trim().is_empty();
    if searching {
        list(page, words::LIST, &rows, &mut items);
        return items;
    }
    // The pages of a part, those in closed folders too.
    let bookmarks = page.bookmarks.borrow();
    let on_bar = bookmarks
        .bar()
        .and_then(|at| bookmarks.items.get(at))
        .map_or(0, Kept::links);
    let split = rows.iter().take_while(|row| row.bar).count();
    let (bar, other) = rows.split_at(split);
    for (name, count, part) in [
        (words::BAR, on_bar, bar),
        (words::OTHER, bookmarks.count() - on_bar, other),
    ] {
        if part.is_empty() {
            continue;
        }
        items.push(Item::new(1, Kind::Subheading, name));
        items.push(Item::new(1, Kind::Text, count.to_string()));
        list(page, name, part, &mut items);
    }
    items
}

/// One list of rows.
fn list(page: &Page, name: &str, rows: &[Row], items: &mut Vec<Item>) {
    items.push(Item::new(1, Kind::List, name));
    let count = rows.len();
    let bookmarks = page.bookmarks.borrow();
    for (number, row) in rows.iter().enumerate() {
        let Some(kept) = bookmarks.get(&row.path) else {
            continue;
        };
        let indent = u8::try_from(row.indent).unwrap_or(u8::MAX);
        let name = kept.name().to_owned();
        let row_name = match kept {
            Kept::Link(link) => format!("{}, {}", link.title, link.url),
            Kept::Folder(_) => format!("{name}, {}", words::folder_description(kept.links())),
        };
        let mut entry = Item::new(2, Kind::Row, row_name);
        entry.indent = indent;
        entry.place = Some((number + 1, count));
        if !row.in_folders.is_empty() {
            entry.description.push(words::in_folders(&row.in_folders));
        }
        items.push(entry);
        let inside = |depth, kind, text: &str| {
            let mut item = Item::new(depth, kind, text);
            item.indent = indent;
            item
        };
        let mut open = inside(3, Kind::Button, &name).stop(Stop::Open(row.path.clone()));
        match kept {
            Kept::Link(link) => {
                open.description.push(link.url.clone());
                items.push(open);
                items.push(inside(3, Kind::Text, shown_address(&link.url)));
            },
            Kept::Folder(_) => {
                open.expanded = Some(page.is_open(&row.path));
                items.push(open);
                items.push(inside(3, Kind::Text, &words::folder_line(kept.links())));
            },
        }
        if !row.in_folders.is_empty() {
            items.push(inside(3, Kind::Text, &words::in_folders(&row.in_folders)));
        }
        let shown = page.menu.as_ref() == Some(&row.path);
        let mut more =
            inside(3, Kind::Button, &words::more_of(&name)).stop(Stop::More(row.path.clone()));
        more.expanded = Some(shown);
        items.push(more);
        if shown {
            let mut edit =
                inside(4, Kind::Button, &words::edit_of(&name)).stop(Stop::Edit(row.path.clone()));
            edit.label = words::EDIT.to_owned();
            items.push(edit);
            let mut delete = inside(4, Kind::Button, &words::delete_of(&name))
                .stop(Stop::Delete(row.path.clone()));
            delete.label = words::DELETE.to_owned();
            items.push(delete);
        }
        if let Some(editing) = page
            .editing
            .as_ref()
            .filter(|editing| editing.path == row.path)
        {
            items.push(inside(3, Kind::Group, &words::edit_of(&name)));
            let mut field = |name: &str, value: &str, stop: Stop| {
                let mut item = inside(4, Kind::Field, name).stop(stop);
                item.value = value.to_owned();
                items.push(item);
            };
            field(words::NAME_FIELD, &editing.name, Stop::Name);
            if matches!(kept, Kept::Link(_)) {
                field(words::ADDRESS_FIELD, &editing.address, Stop::Address);
            }
            let choice = words::folder_choice(&page.folder_names(editing));
            items.push(inside(4, Kind::Button, &choice).stop(Stop::Folder));
            for (label, stop) in [(words::SAVE, Stop::Save), (words::CANCEL, Stop::Cancel)] {
                items.push(inside(4, Kind::Button, label).stop(stop));
            }
            if let Some(error) = &editing.error {
                items.push(inside(4, Kind::Status, error));
            }
        }
    }
}

/// Whether the keyboard is on this item.
pub fn has_keyboard(page: &Page, item: &Item) -> bool {
    item.stop.as_ref() == Some(&page.focus)
}

/// The place in the list of the item that has the keyboard.
pub fn keyboard_index(page: &Page, items: &[Item]) -> Option<usize> {
    items.iter().position(|item| has_keyboard(page, item))
}

#[cfg(test)]
mod tests {
    use super::super::model::Bookmarks;
    use super::super::page::{Key, Page};
    use super::*;

    fn page() -> Page {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add_link(&[], "The Rust Book", "https://doc.rust-lang.org/book/", 1);
        let folder = bookmarks.add_folder(&[], "Reading", 2).unwrap();
        bookmarks.add_link(&folder, "Example Domain", "https://example.org/", 3);
        Page::new(bookmarks, None)
    }

    /// "Edit" and "Delete" are in the menu of the row's dots.
    fn choose(page: &mut Page, stop: Stop) {
        if let Stop::Edit(path) | Stop::Delete(path) = &stop {
            page.click(Stop::More(path.clone()));
        }
        page.click(stop);
    }

    fn names(items: &[Item]) -> Vec<String> {
        items.iter().map(|item| item.name.clone()).collect()
    }

    #[test]
    fn the_form_of_import_is_a_group_with_its_field_and_buttons_in_the_order_of_tab() {
        let mut page = page();
        page.click(Stop::Import);
        let items = describe(&page);
        let in_items: Vec<Stop> = items.iter().filter_map(|item| item.stop.clone()).collect();
        assert_eq!(in_items, page.stops());
        let group = items
            .iter()
            .position(|item| item.kind == Kind::Group)
            .unwrap();
        assert_eq!(items[group].name, "Import bookmarks from a file");
        assert_eq!(items[group].depth, 1);
        assert!(
            items[group + 1..group + 5]
                .iter()
                .all(|item| item.depth == 2)
        );
        assert_eq!(items[keyboard_index(&page, &items).unwrap()].name, "File");
        // Export has its own words.
        page.click(Stop::Export);
        let items = describe(&page);
        assert!(names(&items).contains(&"Export bookmarks to a file".to_owned()));
        assert!(names(&items).contains(&"Export file".to_owned()));
        assert!(!names(&items).contains(&"Import file".to_owned()));
    }

    #[test]
    fn an_empty_page_says_how_to_keep_a_page() {
        let items = describe(&Page::new(Bookmarks::default(), None));
        assert_eq!(items[0].kind, Kind::Document);
        assert_eq!(
            items.last().map(|item| item.name.as_str()),
            Some(words::EMPTY)
        );
        assert!(items.iter().all(|item| item.kind != Kind::List));
    }

    #[test]
    fn every_stop_of_the_page_is_one_item_in_the_order_of_tab() {
        let mut page = page();
        choose(&mut page, Stop::Edit(vec![0]));
        let items = describe(&page);
        let in_items: Vec<Stop> = items.iter().filter_map(|item| item.stop.clone()).collect();
        assert_eq!(in_items, page.stops());
    }

    #[test]
    fn each_part_has_its_heading_its_count_and_its_own_list() {
        let mut page = page();
        let bar = page.bookmarks.borrow_mut().ensure_bar(words::BAR, 4);
        page.bookmarks
            .borrow_mut()
            .add_link(&bar, "On the bar", "https://a.test/", 5);
        let items = describe(&page);
        let from = items
            .iter()
            .position(|item| item.kind == Kind::Subheading)
            .unwrap();
        let parts: Vec<&str> = items[from..]
            .iter()
            .filter(|item| item.depth == 1)
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(
            parts,
            [words::BAR, "1", words::BAR, words::OTHER, "2", words::OTHER]
        );
        // With something typed there is one list and no heading.
        for c in "a".chars() {
            page.text(&c.to_string());
        }
        let items = describe(&page);
        assert!(items.iter().all(|item| item.kind != Kind::Subheading));
        assert_eq!(
            items.iter().filter(|item| item.kind == Kind::List).count(),
            1
        );
    }

    #[test]
    fn a_folder_says_whether_it_is_open_and_the_menu_is_there_only_while_shown() {
        let mut page = page();
        let folder = |page: &Page| {
            describe(page)
                .into_iter()
                .find(|item| item.stop == Some(Stop::Open(vec![1])))
                .unwrap()
        };
        assert_eq!(folder(&page).expanded, Some(true));
        assert!(names(&describe(&page)).contains(&"Folder · 1 bookmark".to_owned()));
        page.click(Stop::Open(vec![1]));
        assert_eq!(folder(&page).expanded, Some(false));
        assert!(!names(&describe(&page)).contains(&"Example Domain".to_owned()));
        assert!(!names(&describe(&page)).contains(&"Edit: Reading".to_owned()));
        page.click(Stop::More(vec![1]));
        let items = describe(&page);
        let dots = items
            .iter()
            .find(|item| item.name == "More for Reading")
            .unwrap();
        assert_eq!(dots.expanded, Some(true));
        assert!(names(&items).contains(&"Edit: Reading".to_owned()));
        assert!(!names(&items).contains(&"Edit: The Rust Book".to_owned()));
    }

    #[test]
    fn rows_say_their_place_and_what_they_are() {
        let items = describe(&page());
        let rows: Vec<&Item> = items.iter().filter(|item| item.kind == Kind::Row).collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0].name,
            "The Rust Book, https://doc.rust-lang.org/book/"
        );
        assert_eq!(rows[1].name, "Reading, folder, 1 bookmark");
        assert_eq!(rows[2].place, Some((3, 3)));
        assert_eq!(rows[2].indent, 1);
        let buttons = names(&items);
        assert!(buttons.contains(&"More for The Rust Book".to_owned()));
        assert!(buttons.contains(&"More for Reading".to_owned()));
        // The row shows the address as the history does; the button says it whole.
        assert!(buttons.contains(&"doc.rust-lang.org/book/".to_owned()));
    }

    #[test]
    fn the_keyboard_is_on_one_item_and_a_result_says_its_folder() {
        let mut page = page();
        for c in "domain".chars() {
            page.text(&c.to_string());
        }
        let items = describe(&page);
        let on = keyboard_index(&page, &items).expect("an item has the keyboard");
        assert_eq!(items[on].kind, Kind::Search);
        let row = items.iter().find(|item| item.kind == Kind::Row).unwrap();
        assert_eq!(row.description, ["In Reading"]);
        assert_eq!(row.indent, 0);
        page.press(Key::Down);
        let items = describe(&page);
        assert_eq!(
            items[keyboard_index(&page, &items).unwrap()].name,
            "Example Domain"
        );
    }

    #[test]
    fn a_deletion_shows_its_line_and_the_undo_button_and_a_search_with_no_match_says_so() {
        let mut page = page();
        choose(&mut page, Stop::Delete(vec![0]));
        let items = describe(&page);
        assert!(
            items
                .iter()
                .any(|item| item.kind == Kind::Status && item.name == "Deleted: The Rust Book")
        );
        assert!(items.iter().any(|item| item.stop == Some(Stop::Undo)));
        page.focus = Stop::Search;
        for c in "zzz".chars() {
            page.text(&c.to_string());
        }
        assert_eq!(describe(&page).last().unwrap().name, words::NO_MATCH);
    }

    #[test]
    fn only_the_pages_own_line_stands_in_the_bar_and_the_reason_under_a_form_scrolls() {
        let mut page = page();
        choose(&mut page, Stop::Delete(vec![0]));
        page.start_edit(&[0]);
        for _ in 0..40 {
            page.backspace();
        }
        page.press(Key::Enter);
        let said: Vec<String> = describe(&page)
            .into_iter()
            .filter(|item| is_said(item.kind, &item.name, page.line.as_deref()))
            .map(|item| item.name)
            .collect();
        assert_eq!(said, ["Deleted: The Rust Book"]);
        assert!(names(&describe(&page)).contains(&words::NO_NAME.to_owned()));
    }

    #[test]
    fn the_edit_form_has_its_fields_its_folder_button_and_its_reason() {
        let mut page = page();
        choose(&mut page, Stop::Edit(vec![0]));
        for _ in 0..40 {
            page.backspace();
        }
        page.press(Key::Enter);
        let items = describe(&page);
        let after_row: Vec<String> = names(&items)
            .into_iter()
            .skip_while(|name| name != "Edit: The Rust Book")
            .collect();
        assert!(after_row.contains(&"Name".to_owned()));
        assert!(after_row.contains(&"Address".to_owned()));
        assert!(after_row.contains(&"Folder: Other bookmarks".to_owned()));
        assert!(after_row.contains(&words::NO_NAME.to_owned()));
        assert_eq!(
            items.iter().find(|item| item.name == "Name").unwrap().value,
            ""
        );
    }
}
