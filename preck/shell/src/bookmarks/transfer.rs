// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files of import and export (issue #83; section 5 of `docs/design/ux/bookmarks.md`): the
//! one place where the bookmarks page reads a file that a person named, or writes one. The page
//! ([`super::page`]) only asks; the window, and the page test, call [`run`] after each key and
//! click, and it does what was asked and tells the page what came of it. Nothing here goes to a
//! network: a path is a path on this computer.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::html;
use super::model::{Folder, Item};
use super::page::{Page, Request};
use crate::strings::bookmarks as words;

/// The biggest file that is read: 32 MiB. Browsers' exports with thousands of bookmarks and
/// their icons are a few; a file bigger than this is not a file of bookmarks.
const BIGGEST: u64 = 32 * 1024 * 1024;

/// The name of the file that export offers.
pub const DEFAULT_NAME: &str = "bookmarks.html";

/// What a person typed as a place, made a path: blanks and the quotes that a file manager's
/// "copy as path" puts around it are taken off, and a leading `~` is the home folder.
pub fn path_of(typed: &str) -> PathBuf {
    let typed = typed.trim();
    let typed = typed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(typed)
        .trim();
    if let Some(rest) = typed.strip_prefix('~') &&
        (rest.is_empty() || rest.starts_with(['/', '\\'])) &&
        let Some(home) = std::env::home_dir()
    {
        return home.join(rest.trim_start_matches(['/', '\\']));
    }
    PathBuf::from(typed)
}

/// The place that the export form offers: the "Downloads" folder of the home folder if there is
/// one, else the home folder, else the folder the program runs in; with a name that is free
/// (`bookmarks.html`, then `bookmarks (2).html`, and so on).
pub fn default_export_path() -> PathBuf {
    let home = std::env::home_dir();
    let folder = home
        .as_deref()
        .map(|home| home.join("Downloads"))
        .filter(|downloads| downloads.is_dir())
        .or(home)
        .unwrap_or_default();
    free_name(&folder, DEFAULT_NAME)
}

/// `name` in `folder`, or with " (2)", " (3)" before its ending, whichever is the first that no
/// file has.
pub fn free_name(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) => (stem, format!(".{ending}")),
        None => (name, String::new()),
    };
    (2..1000)
        .map(|number| folder.join(format!("{stem} ({number}){ending}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

/// Reads and parses the file at a place, into what [`html::parse`] makes of it.
pub fn read(path: &Path) -> Result<html::Parsed, String> {
    // A folder is asked first: Windows refuses to open one, and the person should be told what
    // it is, not that it is not allowed.
    let meta = std::fs::metadata(path).map_err(|error| words::read_failed(&error))?;
    if meta.is_dir() {
        return Err(words::FILE_IS_A_FOLDER.to_owned());
    }
    if meta.len() > BIGGEST {
        return Err(words::FILE_TOO_BIG.to_owned());
    }
    let file = std::fs::File::open(path).map_err(|error| words::read_failed(&error))?;
    let mut bytes = Vec::new();
    file.take(BIGGEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| words::read_failed(&error))?;
    if bytes.len() as u64 > BIGGEST {
        return Err(words::FILE_TOO_BIG.to_owned());
    }
    // The browsers write UTF-8; a byte that is not is replaced and the rest is read.
    html::parse(&String::from_utf8_lossy(&bytes))
}

/// Writes a file that is not there yet; a file that is there is never replaced.
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| words::write_failed(&error))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.flush())
        .map_err(|error| words::write_failed(&error))
}

/// Does what the page asked for since the last call, if it asked for anything: reads the file
/// and puts what is in it in a folder of its own, or writes the file. `now` is the time to give
/// the new folder.
pub fn run(page: &mut Page, now: u64) {
    match page.take_request() {
        None => {},
        Some(Request::Import(typed)) => {
            if typed.trim().is_empty() {
                return page.transfer_failed(words::NO_FILE_TO_IMPORT);
            }
            let path = path_of(&typed);
            match read(&path) {
                Err(why) => page.transfer_failed(&why),
                Ok(parsed) if parsed.links == 0 => page.transfer_failed(words::NO_PAGES_IN_FILE),
                Ok(parsed) => {
                    let name =
                        words::imported_folder(path.file_name().and_then(|name| name.to_str()));
                    let folder = Item::Folder(Folder {
                        name,
                        bar: false,
                        added: now,
                        items: parsed.items,
                    });
                    page.imported(folder, parsed.links, parsed.skipped);
                },
            }
        },
        Some(Request::Export(typed)) => {
            if typed.trim().is_empty() {
                return page.transfer_failed(words::NO_PLACE_TO_SAVE);
            }
            let path = path_of(&typed);
            let text = html::write(&page.bookmarks.borrow());
            match write(&path, &text) {
                Err(why) => page.transfer_failed(&why),
                Ok(()) => page.exported(&path.display().to_string()),
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::model::Bookmarks;
    use crate::bookmarks::page::{Key, Stop};

    fn page_with_one() -> Page {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add_link(&[], "One", "https://a.test/", 1);
        Page::new(bookmarks, None)
    }

    fn type_into(page: &mut Page, text: &str) {
        page.text(text);
    }

    /// "Edit" and "Delete" are in the menu of the row's dots.
    fn choose(page: &mut Page, stop: Stop) {
        if let Stop::Edit(path) | Stop::Delete(path) = &stop {
            page.click(Stop::More(path.clone()));
        }
        page.click(stop);
    }

    #[test]
    fn a_typed_place_loses_its_blanks_and_quotes() {
        assert_eq!(path_of("  /tmp/a.html "), PathBuf::from("/tmp/a.html"));
        assert_eq!(
            path_of("\"C:\\Users\\me\\a b.html\""),
            PathBuf::from("C:\\Users\\me\\a b.html")
        );
        if let Some(home) = std::env::home_dir() {
            assert_eq!(path_of("~/x.html"), home.join("x.html"));
            assert_eq!(path_of("~"), home);
        }
        assert_eq!(path_of("~other/x"), PathBuf::from("~other/x"));
    }

    #[test]
    fn a_free_name_is_numbered_before_its_ending() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(
            free_name(folder.path(), "bookmarks.html"),
            folder.path().join("bookmarks.html")
        );
        std::fs::write(folder.path().join("bookmarks.html"), "x").unwrap();
        assert_eq!(
            free_name(folder.path(), "bookmarks.html"),
            folder.path().join("bookmarks (2).html")
        );
        std::fs::write(folder.path().join("bookmarks (2).html"), "x").unwrap();
        assert_eq!(
            free_name(folder.path(), "bookmarks.html"),
            folder.path().join("bookmarks (3).html")
        );
    }

    #[test]
    fn a_file_is_exported_once_and_never_replaced_and_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("out.html");
        let mut page = page_with_one();
        page.click(Stop::Export);
        for _ in 0..400 {
            page.backspace();
        }
        type_into(&mut page, &file.display().to_string());
        page.press(Key::Enter);
        run(&mut page, 5);
        assert!(file.exists());
        assert!(
            page.line
                .as_deref()
                .unwrap()
                .starts_with("Exported 1 bookmark to ")
        );
        assert!(page.transfer.is_none());
        let parsed = read(&file).unwrap();
        assert_eq!(parsed.items, page.bookmarks.borrow().items);
        // The same name again is refused, in words, and the file is as it was.
        let before = std::fs::read_to_string(&file).unwrap();
        page.click(Stop::Export);
        for _ in 0..400 {
            page.backspace();
        }
        type_into(&mut page, &file.display().to_string());
        page.press(Key::Enter);
        run(&mut page, 5);
        assert_eq!(
            page.transfer.as_ref().and_then(|t| t.error.as_deref()),
            Some(words::FILE_EXISTS)
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    }

    #[test]
    fn a_file_that_is_missing_a_folder_or_not_bookmarks_is_refused_in_words() {
        let folder = tempfile::tempdir().unwrap();
        let mut page = page_with_one();
        let try_import = |page: &mut Page, typed: &str| -> String {
            page.click(Stop::Import);
            for _ in 0..400 {
                page.backspace();
            }
            type_into(page, typed);
            page.press(Key::Enter);
            run(page, 5);
            page.transfer
                .as_ref()
                .and_then(|t| t.error.clone())
                .expect("an error")
        };
        let missing = folder.path().join("nothing.html");
        assert_eq!(
            try_import(&mut page, &missing.display().to_string()),
            words::FILE_NOT_FOUND
        );
        assert_eq!(
            try_import(&mut page, &folder.path().display().to_string()),
            words::FILE_IS_A_FOLDER
        );
        let text = folder.path().join("a.txt");
        std::fs::write(&text, "Just some words.").unwrap();
        assert_eq!(
            try_import(&mut page, &text.display().to_string()),
            words::NOT_A_BOOKMARKS_FILE
        );
        let empty = folder.path().join("empty.html");
        std::fs::write(&empty, "<DL><p></DL>").unwrap();
        assert_eq!(
            try_import(&mut page, &empty.display().to_string()),
            words::NO_PAGES_IN_FILE
        );
        assert_eq!(try_import(&mut page, "   "), words::NO_FILE_TO_IMPORT);
        // Nothing was changed by any of these.
        assert_eq!(page.bookmarks, page_with_one().bookmarks);
        assert!(!page.take_changed());
    }

    #[test]
    fn an_imported_file_goes_into_a_folder_of_its_own_beside_what_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("from-firefox.html");
        std::fs::write(
            &file,
            "<DL><DT><H3>Menu</H3><DL><DT><A HREF=\"https://b.test/\">B</A></DL>\
             <DT><A HREF=\"javascript:1\">J</A></DL>",
        )
        .unwrap();
        let mut page = page_with_one();
        page.click(Stop::Import);
        type_into(&mut page, &file.display().to_string());
        page.press(Key::Enter);
        run(&mut page, 99);
        assert_eq!(page.bookmarks.borrow().items.len(), 2);
        assert_eq!(page.bookmarks.borrow().count(), 2);
        let bookmarks = page.bookmarks.borrow().clone();
        let Some(Item::Folder(imported)) = bookmarks.get(&[1]) else {
            panic!("the imported folder");
        };
        assert_eq!(imported.name, "Imported from from-firefox.html");
        assert_eq!(imported.added, 99);
        assert_eq!(
            page.line.as_deref(),
            Some(
                "Imported 1 bookmark into the folder Imported from from-firefox.html. 1 entry was left out: it is not a page of the web or a file."
            )
        );
        assert!(page.take_changed());
        assert_eq!(page.focus, Stop::More(vec![1]));
        // It can be taken away at once, with the folder's own Delete and Undo.
        choose(&mut page, Stop::Delete(vec![1]));
        assert_eq!(page.bookmarks.borrow().count(), 1);
        page.click(Stop::Undo);
        assert_eq!(page.bookmarks.borrow().count(), 2);
    }
}
