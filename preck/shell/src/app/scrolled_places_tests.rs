// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The places that a screen reader is told of what stands in a part that has scrolled (issue
//! #2387). The whole window is built as the program draws it, in a low room, and looked at as the
//! program looks at it. It needs no display and no engine.

use iced::advanced::clipboard;
use iced::advanced::widget::operation::black_box;
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
use iced::{Event, Pixels, mouse};
use iced_runtime::user_interface::{Cache, UserInterface};

use super::windows::{Scoped, mark, marked};
use super::*;
use crate::download::{Action, Entry, State as DownloadState};
use crate::download_page::Stop as DownloadStop;
use crate::look::System;

type Places = HashMap<Part, Rect>;

fn app() -> App {
    let system = System {
        dark: false,
        contrast: None,
    };
    App::without_engine(Options::default(), system).0
}

fn renderer() -> iced::Renderer {
    crate::drawing::processor_renderer(crate::fonts::REGULAR, Pixels(look::TEXT))
}

/// What the program's look finds in the window as it stands.
fn look_at<'a>(
    app: &App,
    id: window::Id,
    window: &mut UserInterface<'a, Message, iced::Theme, iced::Renderer>,
    renderer: &iced::Renderer,
) -> Places {
    let mut operation = Scoped::new(mark(id), Box::new(app.look_at_window()));
    window.operate(renderer, &mut black_box(&mut operation));
    match operation.finish() {
        Outcome::Some(found) => found.parts,
        _ => panic!("the look has no answer"),
    }
}

/// The middle of a place, as the tree measures.
fn centre(rect: Rect) -> accesskit::Point {
    accesskit::Point::new((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0)
}

/// The middle of a place, as the pointer is told.
fn middle(rect: Rect) -> Point {
    let at = centre(rect);
    Point::new(at.x as f32, at.y as f32)
}

/// What the window says to a press of the left button at `at`.
fn press_at(
    window: &mut UserInterface<'_, Message, iced::Theme, iced::Renderer>,
    renderer: &mut iced::Renderer,
    at: Point,
) -> Vec<Message> {
    let mut said = Vec::new();
    let _ = window.update(
        &[
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ],
        mouse::Cursor::Available(at),
        renderer,
        &mut clipboard::Null,
        &mut said,
    );
    said
}

/// Thirty downloads and the panel turned to its end with the wheel: each button that is in view
/// answers a press at the place reported for it, the rows hold their buttons, and with the menu of
/// a row open so does its entry.
#[test]
fn the_scrolled_downloads_panel_reports_what_is_on_the_screen() {
    let room = Size::new(900.0, 330.0);
    let folder = tempfile::tempdir().expect("a folder");
    let mut app = app();
    app.downloads.borrow_mut().list = crate::download_list::List::in_memory();
    for n in 0..30 {
        app.downloads.borrow_mut().list.add(Entry {
            id: 0,
            name: format!("{n}.zip"),
            folder: folder.path().to_string_lossy().into_owned(),
            url: format!("https://example.org/{n}"),
            ask_url: String::new(),
            host: "example.org".to_string(),
            state: DownloadState::Finished,
            received: 10,
            total: Some(10),
            accepts_ranges: true,
            validator: None,
            referrer: None,
            repeatable: true,
            started: 0,
        });
    }
    let _ = app.toggle_downloads();
    let _ = app.update(Message::Input);

    let screen = app.downloads_bar().and_then(|bar| bar.panel).expect("open");
    let stops = screen.stops();
    let rows = screen.rows.len();
    let last_dots = stops
        .iter()
        .position(|stop| *stop == DownloadStop::More { row: rows - 1 })
        .expect("the dots of the last row");

    for menu in [false, true] {
        if menu {
            let _ = app.update(Message::DownloadsPanelPressed(last_dots));
        }
        let screen = app.downloads_bar().and_then(|bar| bar.panel).expect("open");
        let stops = screen.stops();
        let id = window::Id::unique();
        let mut renderer = renderer();
        let mut window = UserInterface::build(
            marked(id, app.view()),
            room,
            Cache::default(),
            &mut renderer,
        );
        let before = look_at(&app, id, &mut window, &renderer);
        let panel = before[&Part::DownloadsPanel];
        // What scrolls is inside the panel's padding: nothing under that can be pressed.
        let padding = f64::from(look::PANEL_PADDING);
        let view = accesskit::Rect {
            x0: panel.x0 + padding,
            y0: panel.y0 + padding,
            x1: panel.x1 - padding,
            y1: panel.y1 - padding,
        };

        // The wheel, to the end. The pointer is at the panel's left edge, clear of a row's menu.
        let at = Point::new(panel.x0 as f32 + 12.0, middle(panel).y);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels {
                x: 0.0,
                y: -10_000.0,
            },
        });
        let mut said = Vec::new();
        let _ = window.update(
            std::slice::from_ref(&wheel),
            mouse::Cursor::Available(at),
            &mut renderer,
            &mut clipboard::Null,
            &mut said,
        );
        // The wheel is a reason to look again.
        assert!(matches!(
            events::input_seen(wheel, event::Status::Captured, id),
            Some(Message::Input)
        ));
        // So is the lift of a finger.
        let lift = Event::Touch(iced::touch::Event::FingerLifted {
            id: iced::touch::Finger(1),
            position: at,
        });
        assert!(matches!(
            events::input_seen(lift, event::Status::Captured, id),
            Some(Message::Input)
        ));
        let places = look_at(&app, id, &mut window, &renderer);
        // The rows of the tree are where their widgets are.
        let tree = access::build(
            &app.access_state(),
            &Layout {
                scale: 1.0,
                parts: places.clone(),
            },
        );
        let listed: Vec<Option<Rect>> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::ListItem)
            .map(|(_, node)| node.bounds())
            .collect();
        let drawn: Vec<Option<Rect>> = (0..rows)
            .map(|row| places.get(&Part::DownloadsPanelRow(row)).copied())
            .collect();
        assert_eq!(listed, drawn);
        assert_eq!(places[&Part::DownloadsPanel], panel, "the panel stays");
        let first = Part::DownloadsPanelRow(0);
        assert!(places[&first].y0 < before[&first].y0, "it has scrolled");
        assert!(places[&first].y0 < panel.y0, "the first row is out of view");

        let entry = |index: usize| {
            screen
                .action_of(stops[index])
                .is_some_and(|(_, action)| action == Action::Remove)
        };

        // Each row holds its buttons, under the row before it. The entry hangs out of its row.
        let mut under = f64::MIN;
        for row in 0..rows {
            let place = places[&Part::DownloadsPanelRow(row)];
            assert!(place.y0 >= under, "{place:?}");
            under = place.y1;
            for (index, stop) in stops.iter().enumerate() {
                if screen.row_stops(row).contains(stop) &&
                    !entry(index) &&
                    let Some(button) = places.get(&Part::DownloadsPanelStop(index))
                {
                    let middle_of_button = centre(*button);
                    assert!(place.contains(middle_of_button), "{button:?} in {place:?}");
                }
            }
        }

        let mut pressed = 0;
        for (index, stop) in stops.iter().enumerate() {
            let Some(place) = places.get(&Part::DownloadsPanelStop(index)).copied() else {
                continue;
            };
            // With the menu open, it is its entry that is pressed: it lies over other buttons.
            if menu != entry(index) || (!menu && !view.contains(centre(place))) {
                continue;
            }
            let said = press_at(&mut window, &mut renderer, middle(place));
            assert!(
                said.iter().any(|message| matches!(
                    message,
                    Message::DownloadsPanelPressed(pressed) if *pressed == index
                )),
                "{stop:?} at {place:?}: {said:?}"
            );
            pressed += 1;
        }
        assert!(pressed >= if menu { 1 } else { 4 }, "{pressed} pressed");
    }
}

/// Turns `area` to its end and looks before and after: what stands in it has moved up, all by the
/// same, and nothing else has.
fn moves_with_its_scroll(app: &App, area: Area, room: Size) {
    let id = window::Id::unique();
    let mut renderer = renderer();
    let mut window = UserInterface::build(
        marked(id, app.view()),
        room,
        Cache::default(),
        &mut renderer,
    );
    let before = look_at(app, id, &mut window, &renderer);
    let mut turn = scroll_to::<()>(
        area.id(),
        AbsoluteOffset {
            x: None,
            y: Some(10_000.0),
        },
    );
    window.operate(&renderer, &mut black_box(&mut turn));
    let after = look_at(app, id, &mut window, &renderer);

    let mut moves = Vec::new();
    for (part, place) in &before {
        let by = place.y0 - after[part].y0;
        if Area::of(*part) == Some(area) {
            moves.push(by);
        } else {
            assert_eq!(by, 0.0, "{area:?}: {part:?} moved");
        }
    }
    assert!(!moves.is_empty(), "{area:?}: nothing to look at");
    assert!(
        moves
            .iter()
            .all(|by| *by > 1.0 && (by - moves[0]).abs() < 0.01),
        "{area:?}: {moves:?}"
    );
}

#[test]
fn the_entries_of_a_scrolled_menu_move_with_it() {
    let mut app = app();
    let _ = app.toggle_menu(false);
    let _ = app.update(Message::Input);
    moves_with_its_scroll(&app, Area::Menu, Size::new(900.0, 260.0));
}

#[test]
fn the_entries_of_a_scrolled_menu_of_a_tab_move_with_it() {
    let mut app = app();
    // With many groups the menu offers many to add the tab to.
    for at in 1..9 {
        app.tabs.open(Tab::default());
        app.tabs.new_group(at).expect("a group");
    }
    let _ = app.open_tab_menu(0, false);
    let _ = app.update(Message::Input);
    moves_with_its_scroll(&app, Area::TabMenu, Size::new(900.0, 260.0));
}

#[test]
fn the_controls_of_a_scrolled_menu_of_a_group_move_with_it() {
    let mut app = app();
    app.tabs.open(Tab::default());
    let group = app.tabs.new_group(0).expect("a group").0;
    let _ = app.open_group_menu(group, false);
    let _ = app.update(Message::Input);
    moves_with_its_scroll(&app, Area::GroupMenu, Size::new(900.0, 220.0));
}

#[test]
fn what_is_in_the_scrolled_site_panel_moves_with_it() {
    let mut app = app();
    let _ = app.toggle_site_panel();
    let _ = app.update(Message::Input);
    moves_with_its_scroll(&app, Area::SitePanel, Size::new(900.0, 180.0));
}

#[test]
fn the_controls_of_the_scrolled_report_page_move_with_it() {
    let mut app = app();
    let _ = app.open_report(report_rules::Kind::Site);
    let _ = app.update(Message::Input);
    moves_with_its_scroll(&app, Area::Report, Size::new(900.0, 300.0));
}
