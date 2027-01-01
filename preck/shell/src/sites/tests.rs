// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use super::edit::{Control, Edit, Entry, Panel};
use super::icons::{MAX_BYTES, MAX_ICONS};
use super::kept::Kept;
use super::store::{FILE, ICONS_FILE, Store};
use super::*;

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 24 * 60 * 60;

fn visited(pages: &[(&str, &[u64])]) -> History {
    let mut history = History::default();
    for (address, ages) in pages {
        let mut ages = ages.to_vec();
        ages.sort_unstable_by(|a, b| b.cmp(a));
        for age in ages {
            assert!(history.visit(address, None, NOW - age * DAY));
        }
    }
    history
}

fn names(tiles: &[Tile]) -> Vec<&str> {
    tiles.iter().map(|tile| tile.name.as_str()).collect()
}

fn icon(shade: u8) -> SiteIcon {
    SiteIcon::new(28, 28, &[shade; 28 * 28 * 4]).expect("an icon")
}

#[test]
fn a_site_is_pinned_changed_and_moved() {
    let mut sites = Sites::default();
    sites
        .pin(
            "  One \n site ",
            &format!("https://{}@one.example/a#b", "ana:secret"),
        )
        .unwrap();
    sites.pin("", "https://www.two.example/").unwrap();
    assert_eq!(sites.pinned()[0].name, "One site");
    assert_eq!(sites.pinned()[0].address, "https://one.example/a#b");
    assert_eq!(sites.pinned()[1].name, "two.example");
    assert_eq!(
        sites.pin("x", "https://one.example/a#b"),
        Err(Refused::Twice)
    );
    assert_eq!(sites.pin("x", "javascript:alert(1)"), Err(Refused::Address));
    let long = format!("https://one.example/{}", "a".repeat(MAX_ADDRESS));
    assert_eq!(sites.pin("x", &long), Err(Refused::Address));

    assert_eq!(
        sites.change(0, "x", "https://www.two.example/"),
        Err(Refused::Twice)
    );
    sites.change(0, "Three", "https://three.example/").unwrap();
    assert_eq!(sites.pinned()[0].name, "Three");

    assert!(sites.move_pin(0, 9));
    assert_eq!(sites.pinned()[1].name, "Three");
    assert!(!sites.move_pin(1, 1));
    assert!(!sites.move_pin(2, 0));
}

#[test]
fn twelve_sites_can_be_pinned() {
    let mut sites = Sites::default();
    for number in 0..MAX_PINNED {
        sites
            .pin("", &format!("https://{number}.example/"))
            .unwrap();
    }
    assert_eq!(sites.pin("", "https://more.example/"), Err(Refused::Full));
    // All of them are shown, though the row of visited sites is shorter.
    let history = visited(&[("https://often.example/", &[0, 0, 0])]);
    let tiles = sites.tiles(Some(&history), &Icons::default(), NOW);
    assert_eq!(tiles.len(), MAX_PINNED);
    assert!(tiles.iter().all(|tile| tile.pinned));
}

#[test]
fn visited_sites_fill_the_row_newer_visits_counting_more() {
    let mut sites = Sites::default();
    sites.pin("Mine", "https://mine.example/start").unwrap();
    let history = visited(&[
        // Three old visits count 90, one new one 100.
        ("https://old.example/", &[40, 40, 40]),
        ("https://new.example/page", &[1]),
        // Two pages of one site are one tile.
        ("http://www.both.example:8080/a", &[2]),
        ("http://www.both.example:8080/b", &[3]),
        ("https://mine.example/other", &[0, 0, 0, 0]),
        ("file:///srv/file.html", &[0, 0, 0, 0]),
    ]);
    let tiles = sites.tiles(Some(&history), &Icons::default(), NOW);
    assert_eq!(
        names(&tiles),
        ["Mine", "both.example", "new.example", "old.example"]
    );
    assert_eq!(tiles[1].address, "http://www.both.example:8080/");
    assert!(tiles[0].pinned && !tiles[1].pinned);
    // No history, or the switch off: the pinned ones alone.
    assert_eq!(names(&sites.tiles(None, &Icons::default(), NOW)), ["Mine"]);

    let many: Vec<String> = (0..20).map(|n| format!("https://s{n}.example/")).collect();
    let many: Vec<(&str, &[u64])> = many.iter().map(|a| (a.as_str(), &[0_u64][..])).collect();
    let tiles = sites.tiles(Some(&visited(&many)), &Icons::default(), NOW);
    assert_eq!(tiles.len(), ROW);
}

#[test]
fn a_removed_site_does_not_come_back_and_undo_puts_it_back() {
    let history = visited(&[
        ("https://a.example/", &[0, 0]),
        ("https://b.example/", &[0]),
    ]);
    let mut sites = Sites::default();
    let shown =
        |sites: &Sites| names(&sites.tiles(Some(&history), &Icons::default(), NOW)).join(" ");
    let removal = sites.remove("https://a.example/");
    assert_eq!(shown(&sites), "b.example");
    sites.undo(removal);
    assert_eq!(shown(&sites), "a.example b.example");

    sites.pin("A", "https://a.example/x").unwrap();
    sites.pin("C", "https://c.example/").unwrap();
    let removal = sites.remove("https://a.example/x");
    assert_eq!(shown(&sites), "C b.example");
    sites.undo(removal);
    assert_eq!(shown(&sites), "A C b.example");

    // Pinning a removed site asks for it again.
    sites.remove("https://b.example/");
    assert_eq!(shown(&sites), "A C");
    sites.pin("B", "https://b.example/").unwrap();
    assert!(sites.removed.is_empty());
}

#[test]
fn clearing_takes_the_removed_list_and_keeps_the_pins() {
    let mut sites = Sites::default();
    sites.pin("A", "https://a.example/").unwrap();
    sites.remove("https://b.example/");
    sites.clear_removed();
    assert!(sites.removed.is_empty());
    assert_eq!(sites.pinned().len(), 1);
}

#[test]
fn the_removed_list_is_bounded() {
    let mut sites = Sites::default();
    for number in 0..=MAX_REMOVED {
        sites.remove(&format!("https://{number}.example/"));
    }
    assert_eq!(sites.removed.len(), MAX_REMOVED);
    assert_eq!(sites.removed[0], "1.example");
}

#[test]
fn icons_are_bounded_in_number_and_bytes_and_go_with_their_site() {
    let mut icons = Icons::default();
    assert!(icons.set("a.example", &icon(1), 1));
    assert!(!icons.set("a.example", &icon(1), 2), "the same picture");
    assert!(icons.set("a.example", &icon(2), 3));
    assert!(!icons.set("", &icon(1), 1));

    // Full-size pictures reach the bytes before the number.
    for number in 0..MAX_ICONS as u64 {
        icons.set(&format!("{number}.example"), &icon(3), 10 + number);
    }
    assert!(icons.bytes() <= MAX_BYTES);
    assert_eq!(icons.len(), MAX_BYTES / (28 * 28 * 4));
    assert!(icons.get("a.example").is_none(), "the oldest went first");
    assert!(icons.get("199.example").is_some());

    // Small ones reach the number first.
    let mut small = Icons::default();
    let dot = SiteIcon::new(1, 1, &[1, 2, 3, 4]).unwrap();
    for number in 0..=MAX_ICONS as u64 {
        small.set(&format!("{number}.example"), &dot, number);
    }
    assert_eq!(small.len(), MAX_ICONS);
    assert!(small.get("0.example").is_none());

    assert!(small.retain_sites(&BTreeSet::from(["5.example".to_owned()])));
    assert_eq!(small.len(), 1);
    assert!(small.clear());
    assert!(small.is_empty());
}

#[test]
fn what_is_written_is_read_again() {
    let folder = tempfile::tempdir().expect("a folder");
    let store = Store::new(folder.path());
    let mut sites = Sites::default();
    sites.pin("A", "https://a.example/").unwrap();
    sites.remove("https://b.example/");
    let mut icons = Icons::default();
    icons.set("a.example", &icon(7), 9);
    store.write_sites(&sites).unwrap();
    store.write_icons(&icons).unwrap();
    let opened = store.open();
    assert_eq!((opened.sites, opened.icons), (sites, icons));
    assert!(!opened.sites_unreadable && !opened.icons_unreadable);
    // With no icon left there is no file.
    store.write_icons(&Icons::default()).unwrap();
    assert!(!folder.path().join(ICONS_FILE).exists());
}

#[test]
fn a_file_that_is_not_one_is_said_to_be_unreadable() {
    let folder = tempfile::tempdir().expect("a folder");
    let store = Store::new(folder.path());
    std::fs::write(folder.path().join(FILE), "{\"form\": 2}").unwrap();
    let mut wide = b"preck-site-icons 1\n\x01\x00a".to_vec();
    wide.extend([0; 8]);
    wide.extend([29, 1]);
    wide.extend([0; 29 * 4]);
    for bytes in [wide, b"preck-site-icons 1\n\x05".to_vec()] {
        std::fs::write(folder.path().join(ICONS_FILE), bytes).unwrap();
        let opened = store.open();
        assert!(opened.sites_unreadable && opened.icons_unreadable);
        assert!(opened.icons.is_empty());
    }
}

#[test]
fn a_tile_without_an_icon_has_a_letter_on_a_colour_that_can_be_read() {
    let tile = |name: &str| Tile {
        name: name.to_owned(),
        address: "https://a.example/".to_owned(),
        pinned: false,
        icon: None,
    };
    assert_eq!(tile("(über) uns").letter(), 'Ü');
    assert_eq!(tile("...").letter(), '?');
    assert_eq!(tile("x").colour(), tile("y").colour());
    for colour in COLOURS {
        let linear = |byte: u8| {
            let part = f64::from(byte) / 255.0;
            if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        let light =
            0.2126 * linear(colour[0]) + 0.7152 * linear(colour[1]) + 0.0722 * linear(colour[2]);
        assert!(1.05 / (light + 0.05) >= 4.5, "{colour:?}");
    }
}

#[test]
fn an_icon_is_kept_only_for_a_site_of_the_history_and_goes_with_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join(ICONS_FILE);
    let mut history = visited(&[("https://a.example/page", &[0])]);
    let mut kept = Kept::open(Some(folder.path()));
    kept.icon_of_visit(&history, "https://b.example/", &icon(1), NOW)
        .unwrap();
    assert!(!file.exists());
    kept.icon_of_visit(&history, "https://a.example/page", &icon(1), NOW)
        .unwrap();
    assert_eq!(
        Kept::open(Some(folder.path())).tiles(Some(&history), NOW)[0].icon,
        Some(icon(1))
    );

    history.remove("https://a.example/page");
    kept.history_changed(&history).unwrap();
    assert!(!file.exists());
    assert!(kept.tiles(Some(&history), NOW).is_empty(), "and its tile");
}

#[test]
fn clear_browsing_data_takes_the_icons_and_the_removed_list() {
    let folder = tempfile::tempdir().expect("a folder");
    let history = visited(&[("https://a.example/", &[0])]);
    let mut kept = Kept::open(Some(folder.path()));
    kept.edit(|sites| sites.pin("A", "https://a.example/"))
        .1
        .unwrap();
    kept.edit(|sites| sites.remove("https://b.example/"))
        .1
        .unwrap();
    kept.icon_of_visit(&history, "https://a.example/", &icon(1), NOW)
        .unwrap();
    kept.clear_browsing_data().unwrap();
    assert!(!folder.path().join(ICONS_FILE).exists());
    let opened = Store::new(folder.path()).open();
    assert!(opened.sites.removed.is_empty());
    assert_eq!(opened.sites.pinned().len(), 1);
}

#[test]
fn a_file_that_cannot_be_read_is_left_as_it_is() {
    let folder = tempfile::tempdir().expect("a folder");
    std::fs::write(folder.path().join(FILE), "not this").unwrap();
    let mut kept = Kept::open(Some(folder.path()));
    kept.edit(|sites| sites.pin("A", "https://a.example/"))
        .1
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(folder.path().join(FILE)).unwrap(),
        "not this"
    );
}

fn row(sites: &Sites, history: Option<&History>) -> Vec<Tile> {
    sites.tiles(history, &Icons::default(), NOW)
}

#[test]
fn the_menu_of_a_tile_offers_what_can_be_done_with_it() {
    let mut sites = Sites::default();
    sites.pin("One", "https://one.example/").unwrap();
    sites.pin("Two", "https://two.example/").unwrap();
    let history = visited(&[("https://often.example/", &[1])]);
    let tiles = row(&sites, Some(&history));
    let mut edit = Edit::default();
    edit.open_menu(&tiles[0]);
    assert_eq!(
        edit.entries(&sites, &tiles),
        [Entry::Change, Entry::MoveRight, Entry::Remove, Entry::Close]
    );
    edit.open_menu(&tiles[1]);
    assert_eq!(
        edit.entries(&sites, &tiles),
        [Entry::Change, Entry::MoveLeft, Entry::Remove, Entry::Close]
    );
    edit.open_menu(&tiles[2]);
    assert_eq!(
        edit.entries(&sites, &tiles),
        [Entry::Pin, Entry::Remove, Entry::Close]
    );
    // While it is open, Tab goes round its entries.
    assert_eq!(
        edit.controls(&sites, &tiles),
        [
            Control::Entry(Entry::Pin),
            Control::Entry(Entry::Remove),
            Control::Entry(Entry::Close)
        ]
    );
    edit.choose(Entry::Pin, &mut sites, &tiles);
    assert_eq!(sites.pinned().len(), 3);
    assert_eq!(edit.panel, None);
}

#[test]
fn a_tile_is_moved_removed_and_put_back() {
    let mut sites = Sites::default();
    sites.pin("One", "https://one.example/").unwrap();
    sites.pin("Two", "https://two.example/").unwrap();
    let tiles = row(&sites, None);
    let mut edit = Edit::default();
    edit.open_menu(&tiles[0]);
    edit.choose(Entry::MoveRight, &mut sites, &tiles);
    assert_eq!(names(&row(&sites, None)), ["Two", "One"]);
    let tiles = row(&sites, None);
    edit.open_menu(&tiles[0]);
    edit.choose(Entry::Remove, &mut sites, &tiles);
    assert_eq!(names(&row(&sites, None)), ["One"]);
    assert_eq!(
        edit.controls(&sites, &row(&sites, None)),
        [Control::Tile(0), Control::Add, Control::Undo]
    );
    edit.undo(&mut sites);
    assert_eq!(names(&row(&sites, None)), ["Two", "One"]);
    assert!(edit.removed.is_none());
}

#[test]
fn the_form_adds_and_changes_and_says_why_not() {
    let mut sites = Sites::default();
    let mut edit = Edit::default();
    let same = |typed: &str| Some(typed.to_owned());
    edit.open_new();
    edit.save(&mut sites, |_| None);
    assert!(matches!(
        edit.panel,
        Some(Panel::Form {
            problem: Some(Refused::Address),
            ..
        })
    ));
    let Some(Panel::Form { name, address, .. }) = &mut edit.panel else {
        panic!("the form stays open");
    };
    *name = "One".to_owned();
    *address = "https://one.example/".to_owned();
    edit.save(&mut sites, same);
    assert_eq!(edit.panel, None);

    let tiles = row(&sites, None);
    edit.open_menu(&tiles[0]);
    edit.choose(Entry::Change, &mut sites, &tiles);
    let Some(Panel::Form { name, .. }) = &mut edit.panel else {
        panic!("the form is open");
    };
    *name = "First".to_owned();
    edit.save(&mut sites, same);
    assert_eq!(names(&row(&sites, None)), ["First"]);
}

#[test]
fn there_is_no_add_a_site_beside_twelve_pins() {
    let mut sites = Sites::default();
    for number in 0..MAX_PINNED {
        sites
            .pin("", &format!("https://{number}.example/"))
            .unwrap();
    }
    let tiles = row(&sites, None);
    assert!(
        !Edit::default()
            .controls(&sites, &tiles)
            .contains(&Control::Add)
    );
}

#[test]
fn a_drag_moves_a_pinned_tile_and_a_press_opens() {
    let mut sites = Sites::default();
    sites.pin("One", "https://one.example/").unwrap();
    sites.pin("Two", "https://two.example/").unwrap();
    let mut edit = Edit {
        dragged: Some(1),
        ..Default::default()
    };
    assert!(edit.release(1, &mut sites));
    edit.dragged = Some(1);
    assert!(!edit.release(0, &mut sites));
    assert_eq!(names(&row(&sites, None)), ["Two", "One"]);
    // Not onto a tile visited often, and not without a press before.
    edit.dragged = Some(0);
    assert!(!edit.release(2, &mut sites));
    assert!(!edit.release(1, &mut sites));
    assert_eq!(names(&row(&sites, None)), ["Two", "One"]);
}
