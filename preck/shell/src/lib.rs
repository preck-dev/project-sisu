// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A minimal browser window.
//!
//! The window is written in Iced. The engine is Servo, used through its embedding API, and drawn
//! into the window as a picture. See `docs/shell.md` for how to build and run it, what is in it
//! and what is not.
//!
//! The parts that need neither the window nor the engine are always built, and are what
//! `cargo test -p preck-shell --no-default-features` tests, quickly and on any system:
//!
//! * [`access`] is the accessibility tree: the name and role of every control of the window.
//! * [`address`] reads what is typed in the address bar.
//! * [`appearance`] reads what the system says about colours: whether a contrast theme is on.
//! * [`bookmarks`] is what is kept as bookmarks, the file in the profile, the suggestions of the
//!   address field and the bookmarks page as a machine that takes keys.
//! * [`broken`] is what the window says when a site does not work: the line under the toolbar,
//!   the pages for a load that failed, the two warnings and the report, as data and rules.
//! * [`check`] is the self-check script behind `preck-shell --check`, and [`check_tabs`] the page
//!   test of the tabs.
//! * [`cli`] reads the command line.
//! * [`commands`] is the list of what the window can be asked to do, and the keys for each.
//! * [`counter`] counts what the blocker stopped on a page, and keeps the list behind "Show".
//! * [`field`] is how the address field's text is counted, and where its caret is.
//! * [`find`] is find in the page: the find bar as a machine, and the script that searches a page.
//! * [`drawing`] is what draws the window: the graphics card, or else the processor.
//! * [`error_output`] writes the lines for the error output without waiting for a reader.
//! * [`first_run`] is the screen before the first use: its views, its keys, what it writes and what
//!   a screen reader is given.
//! * [`focus`] is which control has the keyboard, and where Tab, Shift+Tab and F6 send it.
//! * [`history`] is the pages that were visited, the file in the profile and the history page as a
//!   machine that takes keys.
//! * [`limit`] is the time limit of a check of the window, and the printing of its steps.
//! * [`licences`] is the page of third-party licences, and the address of the source.
//! * [`icons`] is the icons of the window's controls, and the one place where they are drawn.
//! * [`look`] has the sizes and the colours, from `palette.toml`.
//! * [`menu`] is the one menu as data: its entries, the line about an update and the dot, and
//!   where the keys go in it.
//! * [`motion`] is how long the window's movements are and how far along one is.
//! * [`animate`] is the widgets that move (built with the window).
//! * [`notice`] is what the window says when a site does not work: the page for a load that
//!   failed, the two warnings and the line under the toolbar, as data and rules.
//! * [`notice_view`] draws them (built with the window).
//! * [`page`] is what the window knows about the page.
//! * [`panel`] is what the panel of the site button holds, as data.
//! * [`settings`] is the settings page: its tree, its search, putting back, the file beside the
//!   program, the settings in the profile, and the page as a machine that takes keys.
//! * [`site`] is the site of a page and the kind of connection that brought it.
//! * [`site_button`] is what the site button shows and says.
//! * [`site_state`] is what the window knows of the button and its panel: the count, the choices
//!   and what a press of the panel does.
//! * [`settings_view`] draws the settings page (built with the window).
//! * [`site_view`] draws the button and its panel (built with the window).
//! * [`start_page`] is the new tab page and the welcome page, as data and rules.
//! * [`switch`] is the switch that turns blocking off for a site, and the list of such sites.
//! * [`tab`] is a tab, and the list of them: opening, closing, moving, and the closed tabs that can be
//!   opened again.
//! * [`tab_row`] is what dragging a tab of the row does, and which tab has its close button.
//! * [`group_row`] is where the labels, tabs and bands of the row are: how wide, which is under
//!   the pointer, how far to scroll.
//! * [`resting`] is the address at rest: which part of it is strong, and what is cut.
//! * [`version`] is the version that the program shows.
//! * [`toolbar`] is the width of the window, also after the text size was changed, and whether
//!   the downloads button still has its words.
//! * [`scroll`] is how far a part that scrolls is scrolled to show a stretch of what is in it.
//! * [`strings`] has every word the window shows.
//! * [`surfaces`] is what hangs in the window and can come and go.
//! * [`suggest`] is the rows that the address field suggests, from the bookmarks and the history.
//! * [`smooth`] is the run of `--check-smooth`: its script, its arithmetic and its report.
//! * [`stats`] is the report of `--stats`.
//! * [`zoom`] is the zoom of pages: the steps, what is kept for each site, and the file.
//!
//! The rest is built with the `window` feature, which is on by default:
//!
//! * [`engine`] is the only code that touches the embedding API.
//! * [`keep_awake`] keeps the screen on while a page holds a screen wake lock.
//! * [`keys`] decides which key presses go to the page and which are the window's, and makes the
//!   engine's key from Iced's.
//! * [`resting_view`] draws the address at rest over the address field.
//! * [`tab_view`] draws the row of tabs.
//! * [`group_view`] draws the labels and bands of the groups of tabs.
//! * [`menu_view`] draws the menu button and the menu.
//! * [`page_view`] is the Iced widget that shows the engine's picture and reports the pointer.
//! * [`press_watch`] says that the left button was pressed over a part of the window, whatever
//!   that part did with it.
//! * [`paint`] gives every widget its style, from the colours of [`look`].
//! * [`watch`] wraps Iced's text field so that the caret, which Iced keeps to itself, can be read.
//! * [`app`] is the window: address bar, buttons, and the glue between the two.
//! * [`bookmarks_view`] draws the bookmarks page and the star in the address field.
//! * [`suggest_view`] draws the panel under the address field.
//! * [`bridge`] joins the window to the system's accessibility interface (on Windows, UI
//!   Automation, through AccessKit's adapter).

// A view is told what it draws by flags (`hovered`, `active`, `dark`), each by its name in the function that
// draws it. An enum for each pair would say no more.
#![allow(clippy::fn_params_excessive_bools)]

// First, for `note!`, which the modules below write their lines with.
#[macro_use]
pub mod error_output;
pub mod access;
pub mod address;
#[cfg(feature = "window")]
pub mod animate;
pub mod appearance;
pub mod autoscroll;
pub mod backdrop;
#[cfg(feature = "window")]
pub mod backdrop_view;
pub mod blocked_days;
pub mod bookmarks;
pub mod broken;
pub mod card_list;
pub mod card_mark;
pub mod card_start;
pub mod check;
pub mod check_downloads;
mod check_end;
pub mod check_place;
pub mod check_stop;
pub mod check_tabs;
pub mod check_typing;
pub mod cli;
pub mod close_question;
pub mod closed_tabs;
pub mod commands;
pub mod counter;
pub mod data_folder;
pub mod download;
pub mod download_list;
pub mod download_page;
pub mod download_transfer;
pub mod drawing;
pub mod ellipsis;
pub mod field;
pub mod file_request;
pub mod find;
pub mod first_run;
#[cfg(feature = "window")]
pub mod first_run_view;
#[cfg(feature = "window")]
pub mod first_run_window;
pub mod focus;
#[cfg(all(test, feature = "window"))]
mod focus_ring_tests;
pub mod group_menu;
#[cfg(feature = "window")]
pub mod group_menu_view;
pub mod group_row;
pub mod history;
pub mod icons;
pub mod licences;
pub mod limit;
pub mod loading;
pub mod look;
pub mod menu;
pub mod motion;
pub mod new_tab;
#[cfg(feature = "window")]
pub mod new_tab_view;
pub mod notice;
pub mod notification;
#[cfg(feature = "window")]
pub mod one_screen;
pub mod pace;
pub mod page;
pub mod page_menu;
pub mod page_message;
pub mod page_tree;
pub mod panel;
pub mod panics;
pub mod permission;
pub mod picture_slots;
#[cfg(feature = "window")]
pub mod pointer_place;
#[cfg(feature = "window")]
pub mod private_mark;
pub mod private_parts;
pub mod report_page;
pub mod resting;
pub mod scroll;
#[cfg(feature = "window")]
pub mod search_engine_row;
pub mod search_engines;
pub mod select;
#[cfg(feature = "window")]
pub mod select_view;
#[cfg(all(windows, feature = "window"))]
pub mod session_end;
pub mod settings;
pub mod sidebar;
pub mod site;
pub mod site_button;
pub mod site_icon;
pub mod site_state;
pub mod sites;
pub mod smooth;
#[cfg(feature = "window")]
pub mod smooth_probe;
pub mod start_page;
pub mod stats;
pub mod strings;
pub mod suggest;
#[cfg(feature = "window")]
pub mod suggest_view;
pub mod surfaces;
pub mod switch;
pub mod tab;
pub mod tab_drag;
pub mod tab_menu;
#[cfg(feature = "window")]
pub mod tab_menu_view;
pub mod tab_row;
pub mod title_bar;
pub mod toolbar;
pub mod tree_gate;
pub mod version;
pub mod window_kind;
pub mod zoom;

#[cfg(feature = "window")]
pub mod app;
#[cfg(feature = "window")]
pub mod bookmarks_view;
#[cfg(feature = "window")]
pub mod bridge;
#[cfg(feature = "window")]
pub mod check_box;
#[cfg(feature = "window")]
pub mod check_location;
#[cfg(feature = "window")]
pub mod check_system_location;
#[cfg(all(windows, feature = "window"))]
mod colour_dialog;
#[cfg(feature = "window")]
pub mod content_process;
#[cfg(feature = "window")]
pub mod crash;
#[cfg(feature = "window")]
pub mod download_manager;
#[cfg(feature = "window")]
pub mod download_view;
#[cfg(feature = "window")]
pub mod engine;
#[cfg(feature = "window")]
pub mod fonts;
#[cfg(feature = "window")]
pub mod frame;
#[cfg(feature = "window")]
pub mod group_view;
#[cfg(feature = "window")]
pub mod history_view;
#[cfg(feature = "window")]
pub mod keep_awake;
#[cfg(feature = "window")]
pub mod keys;
#[cfg(feature = "window")]
pub mod list_view;
#[cfg(feature = "window")]
pub mod menu_view;
#[cfg(feature = "window")]
pub mod notice_view;
#[cfg(feature = "window")]
pub mod notification_view;
#[cfg(feature = "window")]
pub mod page_view;
#[cfg(feature = "window")]
pub mod paint;
#[cfg(feature = "window")]
mod picture_clipboard;
#[cfg(feature = "window")]
pub mod popup;
#[cfg(feature = "window")]
pub mod press_watch;
#[cfg(feature = "window")]
pub mod private_clipboard;
#[cfg(all(target_os = "windows", feature = "window"))]
mod private_dialog;
#[cfg(feature = "window")]
pub mod question_view;
#[cfg(feature = "window")]
pub mod raised;
#[cfg(feature = "window")]
pub mod repaint;
#[cfg(feature = "window")]
pub mod report_view;
#[cfg(feature = "window")]
pub mod resting_view;
#[cfg(all(test, feature = "window"))]
mod ring_tests;
#[cfg(feature = "window")]
pub mod screen;
#[cfg(feature = "window")]
pub mod settings_view;
#[cfg(all(windows, feature = "window"))]
pub mod shared_picture;
#[cfg(feature = "window")]
pub mod sidebar_view;
#[cfg(feature = "window")]
pub mod site_view;
#[cfg(feature = "window")]
pub mod start_view;
#[cfg(feature = "window")]
pub mod tab_view;
#[cfg(feature = "window")]
pub mod tap;
#[cfg(feature = "window")]
pub mod title_bar_view;
#[cfg(feature = "window")]
pub mod watch;
