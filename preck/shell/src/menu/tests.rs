// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The rules of the menu that are about its data, by their identifiers.

use super::*;

fn keys(command: Command) -> Option<String> {
    command.shortcuts().first().map(|key| key.describe())
}

fn menu_of(update: Option<&Update>, find: bool, zoom: Option<u32>) -> Menu {
    Menu::new(&Facts { update, find, zoom }, keys)
}

/// The menu on a page of the web.
fn web() -> Menu {
    menu_of(None, true, Some(100))
}

fn update(kind: UpdateKind, days_waiting: u32) -> Update {
    Update {
        kind,
        line: words::about_waiting("1.4.3"),
        days_waiting,
    }
}

const ZOOM_ROW: [Stop; 3] = [Stop::ZoomOut, Stop::ZoomReset, Stop::ZoomIn];

#[test]
fn mn2_and_mn4_only_the_built_entries_are_there_in_their_groups_and_order() {
    let menu = web();
    let groups: Vec<Vec<&str>> = menu
        .groups
        .iter()
        .map(|group| group.iter().map(|item| item.entry.label()).collect())
        .collect();
    assert_eq!(
        groups,
        [
            vec!["Open a new tab", "New window", "New private window"],
            vec!["Bookmarks", "History", "Downloads"],
            vec!["Zoom", "Find in page"],
            vec!["Settings", "About"],
        ]
    );
}

#[test]
fn mn2_the_list_of_entries_is_that_of_the_specification() {
    // The table of rule MN2: group, words, commands, key, whether it is built.
    let page = include_str!("../../../../docs/design/ux/menu.md");
    let rows: Vec<Vec<&str>> = page
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.starts_with("| 1 |") ||
                line.starts_with("| 2 |") ||
                line.starts_with("| 3 |") ||
                line.starts_with("| 4 |")
        })
        .map(|line| line.trim_matches('|').split('|').map(str::trim).collect())
        .collect();
    assert_eq!(rows.len(), Entry::ALL.len());
    for (row, entry) in rows.iter().zip(Entry::ALL) {
        assert_eq!(row[0], entry.group().to_string(), "{entry:?}");
        assert_eq!(row[1], entry.label());
        let commands: Vec<String> = match entry.action() {
            Some(Action::Command(command)) => vec![format!("`{}`", command.name())],
            Some(Action::Zoom) => ZOOM_ROW
                .iter()
                .filter_map(|stop| stop.command())
                .map(|command| format!("`{}`", command.name()))
                .collect(),
            Some(Action::About) | None => Vec::new(),
        };
        assert_eq!(row[2], commands.join(", "), "{entry:?}");
        // MN3: the key of the table is the first key of the command.
        let key = match entry.action() {
            Some(Action::Command(command)) => keys(command).unwrap_or_default(),
            _ => String::new(),
        };
        assert_eq!(row[3], key, "{entry:?}");
        assert_eq!(
            row[4].starts_with("yes"),
            entry.action().is_some(),
            "{entry:?}"
        );
    }
}

#[test]
fn mn3_an_entry_sends_its_command_and_shows_that_commands_first_key() {
    let menu = web();
    let shown: Vec<(Entry, Option<Command>, Option<&str>)> = menu
        .items()
        .map(|item| {
            (
                item.entry,
                Stop::Entry(item.entry).command(),
                item.keys.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (Entry::NewTab, Some(Command::NewTab), Some("Ctrl+T")),
            (Entry::NewWindow, Some(Command::NewWindow), Some("Ctrl+N")),
            (
                Entry::NewPrivateWindow,
                Some(Command::NewPrivateWindow),
                Some("Ctrl+Shift+N"),
            ),
            (
                Entry::Bookmarks,
                Some(Command::ShowBookmarks),
                Some("Ctrl+Shift+O")
            ),
            (Entry::History, Some(Command::ShowHistory), Some("Ctrl+H")),
            (
                Entry::Downloads,
                Some(Command::OpenDownloads),
                Some("Ctrl+J")
            ),
            (Entry::Zoom, None, None),
            (Entry::Find, Some(Command::Find), Some("Ctrl+F")),
            (Entry::Settings, Some(Command::OpenSettings), Some("Ctrl+,")),
            (Entry::About, None, None),
        ]
    );
    assert_eq!(Entry::About.action(), Some(Action::About));
    assert_eq!(
        ZOOM_ROW.map(Stop::command),
        [
            Some(Command::ZoomOut),
            Some(Command::ZoomReset),
            Some(Command::ZoomIn)
        ]
    );
}

#[test]
fn mn5_an_entry_that_cannot_be_used_stays_and_is_skipped() {
    let menu = menu_of(None, false, None);
    let off: Vec<Entry> = menu
        .items()
        .filter(|item| !item.enabled)
        .map(|item| item.entry)
        .collect();
    assert_eq!(off, [Entry::Zoom, Entry::Find]);
    assert!(!menu.zoomable);
    assert_eq!(
        menu.step(Some(Stop::Entry(Entry::Downloads)), Move::Down),
        Some(Stop::Entry(Entry::Settings))
    );
    assert_eq!(
        menu.step(Some(Stop::Entry(Entry::Downloads)), Move::Tab),
        Some(Stop::Entry(Entry::Settings))
    );
}

#[test]
fn mn6_the_zoom_row_is_three_buttons_and_shows_the_zoom_of_the_page() {
    let menu = menu_of(None, true, Some(125));
    assert_eq!(menu.zoom_words(), "125%");
    let stops = menu.stops();
    let at = stops.iter().position(|stop| *stop == Stop::ZoomOut);
    assert_eq!(&stops[at.unwrap()..][..3], ZOOM_ROW);
}

#[test]
fn mn6_and_mn11_the_zoom_leaves_the_menu_open_and_another_command_closes_it() {
    for command in ZOOM_ROW.iter().filter_map(|stop| stop.command()) {
        assert!(stays_open(command), "{command:?}");
    }
    for command in [
        Command::NextControl,
        Command::PreviousControl,
        Command::PressFocused,
    ] {
        assert!(stays_open(command), "{command:?}");
    }
    for command in Command::ALL {
        // Choosing an entry closes the menu, and so does the same command by its key.
        if web()
            .items()
            .any(|item| Stop::Entry(item.entry).command() == Some(command))
        {
            assert!(!stays_open(command), "{command:?}");
        }
    }
    assert!(!stays_open(Command::SwitchPane));
    assert!(!stays_open(Command::FocusAddress));
}

#[test]
fn mn11_the_keyboard_is_on_the_first_entry_only_when_it_opened_the_menu() {
    assert_eq!(web().opened(true), Some(Stop::Entry(Entry::NewTab)));
    assert_eq!(web().opened(false), None);
}

#[test]
fn mn12_the_menu_is_as_wide_as_drawn_and_never_wider_than_the_window() {
    assert_eq!(width(330.0, 1000.0, 12.0), 330.0);
    assert_eq!(width(330.0, 600.0, 12.0), 330.0);
    assert_eq!(width(330.0, 300.0, 12.0), 276.0);
    assert_eq!(width(330.0, 10.0, 12.0), 0.0);
}

#[test]
fn mn8_the_line_is_above_the_entries_with_the_button_of_its_case() {
    assert_eq!(web().line, None);
    let waiting = update(UpdateKind::Waiting, 0);
    let menu = menu_of(Some(&waiting), true, Some(100));
    assert_eq!(
        menu.line,
        Some((
            "Version 1.4.3 has been downloaded. It is installed when you next start the browser."
                .to_owned(),
            Some(LineButton::RestartNow)
        ))
    );
    assert_eq!(menu.stops().first(), Some(&Stop::Update));
    // A line that says that something went wrong has no button, and is not a control.
    let failed = update(UpdateKind::Failed, 0);
    let menu = menu_of(Some(&failed), true, Some(100));
    assert_eq!(menu.stops().first(), Some(&Stop::Entry(Entry::NewTab)));
    use UpdateKind::*;
    for (kind, button) in [
        (Urgent, Some(LineButton::RestartNow)),
        (Metered, Some(LineButton::DownloadNow)),
        (MeteredUrgent, Some(LineButton::DownloadNow)),
        (NotDownloaded, Some(LineButton::DownloadNow)),
        (NotDownloadedUrgent, Some(LineButton::DownloadNow)),
        (HeldBack, Some(LineButton::DownloadNow)),
        (WentBack, Some(LineButton::DownloadNow)),
        (TwoAnswers, None),
        (CannotInstall, None),
    ] {
        assert_eq!(update(kind, 0).button(), button, "{kind:?}");
    }
}

#[test]
fn mn9_the_dot_waits_a_few_days_is_at_once_when_urgent_and_never_for_a_fault() {
    use UpdateKind::*;
    for kind in [Waiting, Metered] {
        assert!(!update(kind, DOT_AFTER_DAYS - 1).dot(), "{kind:?}");
        assert!(update(kind, DOT_AFTER_DAYS).dot(), "{kind:?}");
    }
    for kind in [Urgent, MeteredUrgent, NotDownloadedUrgent] {
        assert!(update(kind, 0).dot(), "{kind:?}");
    }
    for kind in [
        NotDownloaded,
        Failed,
        HeldBack,
        WentBack,
        TwoAnswers,
        CannotInstall,
    ] {
        assert!(!update(kind, 100).dot(), "{kind:?}");
    }
}

#[test]
fn mn10_down_and_up_go_through_the_entries_and_round_and_home_and_end_to_the_ends() {
    let waiting = update(UpdateKind::Waiting, 0);
    let menu = menu_of(Some(&waiting), true, Some(100));
    let new_tab = Stop::Entry(Entry::NewTab);
    let about = Stop::Entry(Entry::About);
    let mut here = menu.first();
    assert_eq!(here, Some(new_tab));
    let mut seen = Vec::new();
    for _ in 0..10 {
        here = menu.step(here, Move::Down);
        seen.push(here.unwrap());
    }
    assert_eq!(
        seen,
        [
            Stop::Entry(Entry::NewWindow),
            Stop::Entry(Entry::NewPrivateWindow),
            Stop::Entry(Entry::Bookmarks),
            Stop::Entry(Entry::History),
            Stop::Entry(Entry::Downloads),
            Stop::ZoomOut,
            Stop::Entry(Entry::Find),
            Stop::Entry(Entry::Settings),
            about,
            new_tab,
        ]
    );
    assert_eq!(menu.step(Some(new_tab), Move::Up), Some(about));
    // Down and Up from any of the three leave the row.
    for stop in ZOOM_ROW {
        assert_eq!(
            menu.step(Some(stop), Move::Down),
            Some(Stop::Entry(Entry::Find))
        );
        assert_eq!(
            menu.step(Some(stop), Move::Up),
            Some(Stop::Entry(Entry::Downloads))
        );
    }
    assert_eq!(menu.step(Some(about), Move::First), Some(new_tab));
    assert_eq!(menu.step(Some(new_tab), Move::Last), Some(about));
    // Opened with the pointer, the keyboard is nowhere.
    assert_eq!(menu.step(None, Move::Down), Some(new_tab));
    assert_eq!(menu.step(None, Move::Up), Some(about));
}

#[test]
fn mn10_tab_goes_through_every_control_and_left_and_right_the_zoom_row() {
    let waiting = update(UpdateKind::Waiting, 0);
    let menu = menu_of(Some(&waiting), true, Some(100));
    let order = menu.stops();
    assert_eq!(order.len(), 13);
    let mut here = None;
    for expected in order.iter().chain(&order[..1]) {
        here = menu.step(here, Move::Tab);
        assert_eq!(here, Some(*expected));
    }
    assert_eq!(
        menu.step(Some(order[0]), Move::ShiftTab),
        order.last().copied()
    );
    assert_eq!(menu.step(None, Move::ShiftTab), order.last().copied());

    let row = |from, to| menu.step(Some(from), to);
    assert_eq!(row(Stop::ZoomOut, Move::Right), Some(Stop::ZoomReset));
    assert_eq!(row(Stop::ZoomReset, Move::Right), Some(Stop::ZoomIn));
    assert_eq!(row(Stop::ZoomIn, Move::Right), Some(Stop::ZoomOut));
    assert_eq!(row(Stop::ZoomOut, Move::Left), Some(Stop::ZoomIn));
    // Elsewhere they do nothing.
    let history = Stop::Entry(Entry::History);
    assert_eq!(row(history, Move::Left), Some(history));
    assert_eq!(row(history, Move::Right), Some(history));
}
