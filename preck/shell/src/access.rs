// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The accessibility tree of the window, built from plain data.
//!
//! Iced tells the system nothing about what is in its window, so a screen reader finds a window
//! with a title bar and nothing else. Here the window describes itself: [`State`] holds what the
//! window shows, [`Layout`] holds where each part is, and [`build`] makes from the two the tree
//! that AccessKit hands to the system (`bridge.rs` is the join). Names and roles are not read
//! from Iced, which has none. They come from the same places the window draws its words from:
//! [`Command::label`] for the buttons, [`strings`] for the rest, and the roles of
//! [`strings::CONTROLS`].
//!
//! Nothing here knows about Iced or about Windows, so the tests need neither, and the tree is
//! checked with AccessKit's own reader, the library every adapter reads a tree with.
//! `docs/design/accessibility-route.md`, section 5.3, calls this piece 2.
//!
//! The address field is a text field to a screen reader (piece 4): its value is the address, its
//! text is in runs the reader can walk by character and by word, and it reports where its caret
//! is and what is selected ([`State::caret`]). A reader can also put the caret somewhere and set
//! the whole value, and says so by the actions `SetTextSelection` and `SetValue`. What Iced's text
//! field keeps to itself is read out of it by `watch.rs`; how a character is counted is
//! `field.rs`.
//!
//! What is *not* here yet, because it is another piece of work (issues of their own):
//!
//! * where each character of the address is on screen (a magnifier that follows the caret
//!   needs it; Iced does not say, see `docs/shell.md`).
//!
//! The page (piece 5, issue #119) is here. [`PAGE`] is a group named "Page". Once an assistive
//! tool has asked for the tree, and the engine has been told to build the page's own tree
//! (`State::page_tree`), the node [`PAGE_GRAFT`] below it is where that tree hangs: it is
//! *grafted* there, in AccessKit's word, and an assistive tool finds the page's headings and
//! links inside the window's own tree. Until then the group has nothing in it. `page_tree.rs`
//! reads the joined trees.
//!
//! Keyboard focus is piece 3 and is here: the tree says which control has the keyboard (the one of
//! [`State::focus`], found by [`node_of`]), and every control that can take it says so, by the
//! action `Focus`. `focus.rs` moves the keyboard; this file only reports it.

use std::collections::HashMap;

use accesskit::{
    Action, Affine, AriaCurrent, Live, Node, NodeId, Rect, Role, TextPosition, TextSelection,
    Toggled, TreeId, TreeInfo, TreeUpdate,
};

use crate::bookmarks::describe::{Item as BookmarkItem, Kind as BookmarkKind};
use crate::close_question;
use crate::commands::Command;
use crate::download_page::{Bar as DownloadBar, Screen as DownloadScreen, Stop as DownloadStop};
use crate::field::{self, Caret};
use crate::find::Facts as FindFacts;
use crate::focus::{Focus, QuestionStop};
use crate::history::describe::Item as HistoryItem;
use crate::notice::{Row as LineRow, Screen};
use crate::notification::Shown as NotificationCard;
use crate::panel::{Control, Panel, Row, View};
use crate::permission::{Answer, Question};
use crate::report_page::{Screen as ReportScreen, Stop as ReportStop};
use crate::settings::describe::{Item as SettingsItem, Kind as SettingsKind};
use crate::sidebar::{Entry, Sidebar};
use crate::site_button::Button;
use crate::strings::{
    self, Control as Kind, broken as strings_broken, downloads as strings_downloads,
    find as strings_find, permission as strings_permission,
};
use crate::tab::group::GroupId;
use crate::title_bar::WindowButton;
use crate::zoom::Indicator as ZoomIndicator;

mod downloads;
mod find;
mod group_menu;
mod menu;
mod notice;
mod page_message;
mod pages;
mod panel;
mod question;
mod report;
mod select;
mod settings;
mod sidebar;
mod suggestions;
mod tab_menu;

use self::downloads::downloads_nodes;
pub use self::downloads::{download_panel_stop_node, download_panel_stop_of};
use self::find::find_nodes;
use self::group_menu::group_menu_nodes;
pub use self::group_menu::{group_menu_stop_node, group_menu_stop_of};
use self::menu::{menu_button_node, menu_nodes};
pub use self::menu::{menu_stop_node, menu_stop_of};
use self::notice::notice_nodes;
pub use self::notice::{line_button_node, line_button_of, ours_button_node, ours_button_of};
use self::page_message::page_message_nodes;
pub use self::page_message::{page_message_node, page_message_stop_of};
pub use self::pages::{
    BookmarksTree, HistoryTree, Star, StartTree, bookmarks_item_of, bookmarks_node,
    history_item_of, history_node,
};
use self::pages::{bookmarks_nodes, page_nodes, start_nodes};
use self::panel::panel_nodes;
pub use self::panel::{control_node, control_of};
pub use self::question::{answer_node, answer_of};
use self::question::{notification_nodes, question_nodes};
use self::report::report_nodes;
pub use self::report::report_radio_of;
use self::select::select_nodes;
pub use self::select::{select_option_node, select_option_of};
use self::settings::settings_nodes;
pub use self::settings::{SettingsTree, settings_item_of, settings_node};
use self::sidebar::sidebar_nodes;
pub use self::sidebar::{SIDE_NAV, side_entry_of, side_node};
use self::suggestions::suggestion_nodes;
pub use self::suggestions::{SuggestionList, suggestion_node, suggestion_of};
use self::tab_menu::tab_menu_nodes;
pub use self::tab_menu::{tab_menu_stop_node, tab_menu_stop_of};

#[cfg(test)]
mod tests;

/// The window itself: the root of the tree.
pub const WINDOW: NodeId = NodeId(1);
pub const TAB_LIST: NodeId = NodeId(2);
pub const TOOLBAR: NodeId = NodeId(3);
pub const BACK: NodeId = NodeId(10);
pub const FORWARD: NodeId = NodeId(11);
pub const RELOAD: NodeId = NodeId(12);
pub const ADDRESS: NodeId = NodeId(13);
/// The site button, at the left end of the address field (`docs/design/ux/site-button.md`, rule
/// SB1): its name, its description and whether its panel is open are all that is said of it. The
/// words "Not secure" and the number beside its shape are part of it (rule SA3), not nodes.
pub const SITE_BUTTON: NodeId = NodeId(14);
/// The button at the end of the row of tabs, which opens a tab: a child of the list of tabs.
pub const NEW_TAB: NodeId = NodeId(15);
/// The title bar that the window draws itself, described as Windows describes its own: the
/// system menu in a menu bar, and the three buttons.
pub const TITLE_BAR: NodeId = NodeId(52);
pub const SYSTEM_MENU_BAR: NodeId = NodeId(53);
pub const SYSTEM_MENU: NodeId = NodeId(54);
const WINDOW_BUTTONS: [NodeId; 3] = [NodeId(55), NodeId(56), NodeId(57)];

/// The node of one of the window's three buttons.
pub fn window_button_node(button: WindowButton) -> NodeId {
    WINDOW_BUTTONS[button as usize]
}

/// The button of the window that a node stands for, if it stands for one.
pub fn window_button_of(node: NodeId) -> Option<WindowButton> {
    WindowButton::ALL
        .into_iter()
        .find(|button| window_button_node(*button) == node)
}
/// The find bar (`docs/design/ux/find-and-zoom.md`, rule FP3): a group between the toolbar and the
/// page that holds its field, the count and three buttons; and the zoom indicator, a button
/// inside the address field (rule PZ5).
pub const FIND_BAR: NodeId = NodeId(20);
pub const FIND_FIELD: NodeId = NodeId(21);
const FIND_COUNT: NodeId = NodeId(22);
const FIND_COUNT_TEXT: NodeId = NodeId(23);
pub const FIND_PREVIOUS: NodeId = NodeId(24);
pub const FIND_NEXT: NodeId = NodeId(25);
pub const FIND_CLOSE: NodeId = NodeId(26);
pub const ZOOM: NodeId = NodeId(27);
/// The area of the window where the page is: a group named "Page". The page's own tree hangs
/// below it, at [`PAGE_GRAFT`], when there is one.
pub const PAGE: NodeId = NodeId(30);
/// The mark of a private window, the first thing in it (rule PM4 of
/// `docs/design/ux/windows.md`).
pub const PRIVATE_MARK: NodeId = NodeId(44);
/// The words of the first page of a private window, and each of its lines after it.
const PRIVATE_PAGE: NodeId = NodeId(45);
const PRIVATE_PAGE_LINE: u64 = 46;
/// The new tab page: a document, and the card of what was blocked. Its stops have the nodes of
/// [`ours_button_node`].
const START_PAGE: NodeId = NodeId(58);
const START_BLOCKED: NodeId = NodeId(59);
const START_SITES_NOTE: NodeId = NodeId(87);
/// Holds the graft. It is hidden while the window shows one of its own pages instead of a page
/// of the web, so that the engine's blank page behind it is not offered to anyone.
pub const PAGE_HOLDER: NodeId = NodeId(31);
/// The node that the engine's tree of the page is grafted onto (`State::page_tree`). It has no
/// children of its own: AccessKit puts the page's root in its place.
pub const PAGE_GRAFT: NodeId = NodeId(32);

/// What the automation id of each of the window's own pages starts with, followed by the page's
/// address (`own-page:about:history`). A check that reads the id tells the window's pages from the
/// web's without knowing their names or titles (issue #386). `is_own_page` in
/// `preck/uia-check/src/lib.rs` reads the same prefix.
pub const OWN_PAGE_ID: &str = "own-page:";

/// Marks the document at `id`, the head of one of the window's own pages, with the automation id
/// that says which page it is. `address` is the page's `about:` address.
fn mark_own_page(nodes: &mut [(NodeId, Node)], id: NodeId, address: &str) {
    if let Some((_, node)) = nodes.iter_mut().find(|(node_id, _)| *node_id == id) {
        node.set_author_id(format!("{OWN_PAGE_ID}{address}"));
    }
}

pub const STATUS: NodeId = NodeId(40);
pub const STATUS_TEXT: NodeId = NodeId(41);
/// The line under the toolbar (`notice.rs`): a status that holds its sentence, its buttons and,
/// after "Copy the address" was pressed, "Copied." (rule NA3 of `docs/design/ux/broken-site.md`).
pub const LINE: NodeId = NodeId(60);
pub const LINE_TEXT: NodeId = NodeId(61);
pub const LINE_COPIED: NodeId = NodeId(62);
/// The page of ours for a failed load, a certificate warning or the page that asks: a document
/// named by its heading (rules NA2 and NA5).
pub const OURS: NodeId = NodeId(70);
/// The buttons of the line, `LINE_BUTTON + the number of the button`.
const LINE_BUTTON: u64 = 100_000;
/// How many numbers a range has whose list has no upper end: more than a list can hold, so that
/// its numbers never run out and never meet another's (issue #2783). These ranges lie above all
/// the others; each starts at a whole number of spans.
const LIST_SPAN: u64 = 1 << 32;
/// The buttons of the page of ours, `OURS_BUTTON + the number of the button`. The page of
/// downloads has some for each of its rows, and its list has no upper end.
const OURS_BUTTON: u64 = 5 * LIST_SPAN;
/// The sentences of the page of ours and what stands under its buttons, in the order they are
/// drawn: `OURS_TEXT + the number of the text`.
const OURS_TEXT: u64 = 300_000;
/// The report page (`report_page.rs`): a document named by its heading. Its stops (the group of
/// choices, the field, the ticks, the report's text and the buttons) have the nodes of
/// [`ours_button_node`], by their number, since the keyboard goes through the stops of a page of
/// the window's own in the same way (`Focus::Stop`).
pub const REPORT: NodeId = NodeId(80);
/// The group of choices "What goes wrong?" and the group of ticks "Add to the report" are the
/// stops' own nodes; the choices are nodes of their own, `REPORT_RADIO + the number of the choice`.
const REPORT_RADIO: u64 = 600_000;
/// The sentences of the report page, `REPORT_TEXT + the number of the sentence`.
const REPORT_TEXT: u64 = 700_000;
/// The group that holds the ticks, "Add to the report".
const REPORT_ADD: NodeId = NodeId(81);
/// "Copied. Nothing was sent.", a status.
const REPORT_COPIED: NodeId = NodeId(82);
const REPORT_COPIED_TEXT: NodeId = NodeId(83);
/// The panel of the site button, and the heading in it that has the keyboard when it opens (rules
/// SA4 and SK1).
pub const PANEL: NodeId = NodeId(50);
pub const PANEL_HEADING: NodeId = NodeId(51);
/// The question that a site's request brings up (`docs/design/ux/permission-prompts.md`, section
/// 12): a dialog named by its label, that is not modal; the alert that says it opened without
/// moving the keyboard (rule PS1); the sentence, where the keyboard lands (rule PK3); and the label
/// after a blocked request, a button beside the site button (rule PS6).
pub const QUESTION: NodeId = NodeId(90);
pub const QUESTION_ALERT: NodeId = NodeId(91);
pub const QUESTION_SENTENCE: NodeId = NodeId(92);
pub const BLOCKED: NodeId = NodeId(93);
/// The card that shows a notification a page was allowed to show (`notification.rs`): a dialog
/// named by its first line, the alert that says it appeared, the title, the text, the count of
/// those waiting, and the button that closes it.
pub const NOTIFICATION: NodeId = NodeId(94);
const NOTIFICATION_ALERT: NodeId = NodeId(95);
const NOTIFICATION_TITLE: NodeId = NodeId(96);
const NOTIFICATION_BODY: NodeId = NodeId(97);
const NOTIFICATION_WAITING: NodeId = NodeId(98);
pub const NOTIFICATION_CLOSE: NodeId = NodeId(99);
/// The downloads button, after the address field (rule DL5 of `docs/design/ux/downloads.md`), and
/// what hangs from it. The panel is a dialog with a list of rows, "Show all downloads" and "Clear
/// the list"; the page `about:downloads` is a document with the same list. The rows of each are
/// numbered from their own base, and the buttons of the panel are `DOWNLOAD_PANEL_STOP + the
/// number of the stop`; the buttons of the page are the nodes of [`ours_button_node`], since the
/// keyboard goes through the stops of a page of the window's own in the same way (`Focus::Stop`).
pub const DOWNLOADS_BUTTON: NodeId = NodeId(18);
/// The question before closing, and its two answers.
pub const CLOSE_QUESTION: NodeId = NodeId(39);
pub const CLOSE_KEEP: NodeId = NodeId(42);
pub const CLOSE_CANCEL: NodeId = NodeId(43);

/// The answer of the question before closing that this node is.
pub fn close_answer_of(node: NodeId) -> Option<close_question::Stop> {
    match node {
        CLOSE_KEEP => Some(close_question::Stop::Keep),
        CLOSE_CANCEL => Some(close_question::Stop::Cancel),
        _ => None,
    }
}

/// The menu button, the last of the toolbar (rule MN1 of `docs/design/ux/menu.md`); the open
/// menu, its line about an update and its zoom row. Its controls are `MENU_STOP + a number of
/// their own` ([`menu_stop_node`]).
pub const MENU_BUTTON: NodeId = NodeId(33);
pub const MENU: NodeId = NodeId(34);
pub const MENU_LINE: NodeId = NodeId(35);
pub const MENU_ZOOM: NodeId = NodeId(36);
const MENU_STOP: u64 = 850_000;
/// The menu of a tab (rule GR3 of `docs/design/ux/tab-groups.md`), and its entries from
/// [`TAB_MENU_STOP`] on.
pub const TAB_MENU: NodeId = NodeId(37);
const TAB_MENU_STOP: u64 = 860_000;
/// "Move to window" in that menu, `TAB_MENU_WINDOW + the number of the window`: windows are
/// numbered without end, so theirs lie above all other nodes.
const TAB_MENU_WINDOW: u64 = 1 << 32;
/// The menu of a group, and its controls from [`GROUP_MENU_STOP`] on.
pub const GROUP_MENU: NodeId = NodeId(38);
const GROUP_MENU_STOP: u64 = 870_000;
/// The drop-down list of a `<select>`, its groups and its options: a page may give it very many,
/// so their numbers are far above the others and below [`TAB_MENU_WINDOW`].
pub const SELECT: NodeId = NodeId(75);
/// The box of a page's `alert`, `confirm` or `prompt`, its words and its controls.
pub const MESSAGE: NodeId = NodeId(4);
const MESSAGE_TEXT: NodeId = NodeId(5);
const MESSAGE_FIELD: NodeId = NodeId(6);
const MESSAGE_TICK: NodeId = NodeId(7);
const MESSAGE_CANCEL: NodeId = NodeId(8);
const MESSAGE_ACCEPT: NodeId = NodeId(9);
/// The first of the colours of the box for a colour field; the others follow it.
const MESSAGE_SWATCH: u64 = 500_000;
const SELECT_GROUP: u64 = 2_000_000_000;
const SELECT_OPTION: u64 = 3_000_000_000;
const SELECT_SPAN: u64 = 1_000_000_000;
pub const DOWNLOADS_PANEL: NodeId = NodeId(84);
const DOWNLOADS_PANEL_LIST: NodeId = NodeId(85);
pub const DOWNLOADS_PAGE: NodeId = NodeId(86);
const DOWNLOADS_PANEL_EMPTY: NodeId = NodeId(88);
const DOWNLOADS_PAGE_EMPTY: NodeId = NodeId(89);
const DOWNLOADS_PAGE_TITLE: NodeId = NodeId(72);
const DOWNLOADS_PAGE_SENTENCE: NodeId = NodeId(73);
const DOWNLOADS_PANEL_NOTE: NodeId = NodeId(74);
/// The headings of the page of downloads and the lists under them, by their number.
const DOWNLOAD_PAGE_HEADING: u64 = 890_000;
const DOWNLOAD_PAGE_LIST: u64 = 880_000;
const DOWNLOAD_PANEL_ROW: u64 = 800_000;
const DOWNLOAD_PANEL_TEXT: u64 = 810_000;
const DOWNLOAD_PANEL_STOP: u64 = 820_000;
const DOWNLOAD_PAGE_ROW: u64 = 3 * LIST_SPAN;
const DOWNLOAD_PAGE_TEXT: u64 = 4 * LIST_SPAN;
/// The three answers, `QUESTION_ANSWER + the number of the answer`, and the lines under the
/// sentence, `QUESTION_TEXT + the number of the line`.
const QUESTION_ANSWER: u64 = 400_000;
const QUESTION_TEXT: u64 = 410_000;
/// The nodes of the panel's controls: one for each [`Control`], so that a request from an
/// assistive tool names the control whatever the panel shows now.
const PANEL_CONTROL: u64 = 3000;
/// The rows of the list behind "Show" are the controls `Site(index)`, from this one on.
const PANEL_SITE: u64 = 3100;
/// The other nodes of the panel (its text, its groups, the addresses of the list) are numbered
/// from this one, in the order they are drawn.
const PANEL_OTHER: u64 = 5000;
/// The items of the settings page are the nodes from this one on: `SETTINGS_FIRST + the place of
/// the item in the list that `settings/describe.rs` makes`.
pub const SETTINGS_FIRST: u64 = 20_000;
/// The items of the bookmarks page are the nodes from this one on: `BOOKMARKS_FIRST + the place
/// of the item in the list that `bookmarks/describe.rs` makes`. A person's bookmarks have no
/// upper end.
pub const BOOKMARKS_FIRST: u64 = 2 * LIST_SPAN;
/// The items of the history page are the nodes from this one on: `HISTORY_FIRST + the place of
/// the item in the list that `history/describe.rs` makes`.
pub const HISTORY_FIRST: u64 = 900_000;
/// The rows of the address field's suggestions: `SUGGESTION_FIRST + the number of the row`.
pub const SUGGESTION_FIRST: u64 = 60_000;
/// The star in the address field (`docs/design/ux/bookmarks.md`, rule BK1), and the list of
/// suggestions under it (rule BK11).
pub const STAR: NodeId = NodeId(16);
pub const SUGGESTIONS: NodeId = NodeId(17);
/// The Enter line at the head of the panel, which can be pressed, and the status that says it
/// when typing pauses (rules A5 and G3 of the address field).
pub const ENTER_LINE: NodeId = NodeId(19);
pub const ENTER_STATUS: NodeId = NodeId(28);
pub const ENTER_STATUS_TEXT: NodeId = NodeId(29);
/// The tabs are the nodes from this one on: `TAB_FIRST + the number of the tab`.
pub const TAB_FIRST: u64 = 100;
/// The labels of the groups of tabs: `GROUP_FIRST + the number of the group`.
const GROUP_FIRST: u64 = 80_000;
/// The text of the address field is in nodes of its own, from this one on: one for every
/// [`RUN`] characters.
pub const ADDRESS_TEXT: u64 = 1000;
/// AccessKit numbers the words of a run of text with one byte, so a run holds at most 255
/// characters. An address can be longer; it is cut into runs of this many.
pub const RUN: usize = 200;

/// The node of the control that has the keyboard. A button that has none (which `focus.rs` never
/// gives the keyboard to) falls back to the window.
pub fn node_of(focus: Focus) -> NodeId {
    match focus {
        Focus::Tab(index) => NodeId(TAB_FIRST + index as u64),
        Focus::Group(id) => NodeId(GROUP_FIRST + u64::from(id)),
        Focus::Window(button) => window_button_node(button),
        Focus::Button(command) => button_node(command).unwrap_or(WINDOW),
        Focus::Site => SITE_BUTTON,
        Focus::Address => ADDRESS,
        Focus::Star => STAR,
        Focus::Find => FIND_FIELD,
        Focus::Page | Focus::Stop(_) => PAGE,
        Focus::Line(index) => line_button_node(index),
        Focus::Heading => PANEL_HEADING,
        Focus::Panel(control) => control_node(control),
        Focus::Blocked => BLOCKED,
        Focus::Notification => NOTIFICATION_CLOSE,
        Focus::Downloads => DOWNLOADS_BUTTON,
        Focus::MenuButton => MENU_BUTTON,
        Focus::Menu(None) => MENU,
        Focus::Menu(Some(stop)) => menu_stop_node(stop),
        Focus::Message(stop) => page_message_node(stop),
        Focus::Select(None) => SELECT,
        Focus::Select(Some(option)) => select_option_node(option),
        Focus::TabMenu(None) => TAB_MENU,
        Focus::TabMenu(Some(stop)) => tab_menu_stop_node(stop),
        Focus::GroupMenu(None) => GROUP_MENU,
        Focus::GroupMenu(Some(stop)) => group_menu_stop_node(stop),
        Focus::Side(entry) => side_node(entry),
        Focus::Download(index) => download_panel_stop_node(index),
        Focus::Question(QuestionStop::Sentence) => QUESTION_SENTENCE,
        Focus::Question(QuestionStop::Answer(answer)) => answer_node(answer),
    }
}

/// The group whose label a node is.
pub fn group_of(node: NodeId) -> Option<GroupId> {
    let number = node.0.checked_sub(GROUP_FIRST)?;
    (number < 10_000)
        .then(|| GroupId::try_from(number).ok())
        .flatten()
}

/// The control that a node stands for, if the node is one that can take the keyboard. An
/// assistive tool that asks for the keyboard to be put on a node (the action `Focus`) is
/// answered with this.
pub fn focus_of(node: NodeId, tabs: usize) -> Option<Focus> {
    if let Some(id) = group_of(node) {
        return Some(Focus::Group(id));
    }
    if node == ADDRESS {
        return Some(Focus::Address);
    }
    if node == SITE_BUTTON {
        return Some(Focus::Site);
    }
    if let Some(button) = window_button_of(node) {
        return Some(Focus::Window(button));
    }
    if node == STAR {
        return Some(Focus::Star);
    }
    if node == FIND_FIELD {
        return Some(Focus::Find);
    }
    if node == PAGE {
        return Some(Focus::Page);
    }
    if node == PANEL_HEADING {
        return Some(Focus::Heading);
    }
    if node == BLOCKED {
        return Some(Focus::Blocked);
    }
    if node == NOTIFICATION_CLOSE {
        return Some(Focus::Notification);
    }
    if node == DOWNLOADS_BUTTON {
        return Some(Focus::Downloads);
    }
    if node == MENU_BUTTON {
        return Some(Focus::MenuButton);
    }
    if node == MENU {
        return Some(Focus::Menu(None));
    }
    if let Some(stop) = menu_stop_of(node) {
        return Some(Focus::Menu(Some(stop)));
    }
    if let Some(stop) = page_message_stop_of(node) {
        return Some(Focus::Message(stop));
    }
    if node == SELECT {
        return Some(Focus::Select(None));
    }
    // Before the menus, whose numbers have no upper end.
    if let Some(option) = select_option_of(node) {
        return Some(Focus::Select(Some(option)));
    }
    if node == TAB_MENU {
        return Some(Focus::TabMenu(None));
    }
    if node == GROUP_MENU {
        return Some(Focus::GroupMenu(None));
    }
    if let Some(stop) = group_menu_stop_of(node) {
        return Some(Focus::GroupMenu(Some(stop)));
    }
    if let Some(stop) = tab_menu_stop_of(node) {
        return Some(Focus::TabMenu(Some(stop)));
    }
    if let Some(index) = download_panel_stop_of(node) {
        return Some(Focus::Download(index));
    }
    if let Some(entry) = side_entry_of(node) {
        return Some(Focus::Side(entry));
    }
    if node == QUESTION_SENTENCE {
        return Some(Focus::Question(QuestionStop::Sentence));
    }
    if let Some(answer) = answer_of(node) {
        return Some(Focus::Question(QuestionStop::Answer(answer)));
    }
    if let Some(control) = control_of(node) {
        return Some(Focus::Panel(control));
    }
    if let Some(index) = line_button_of(node) {
        return Some(Focus::Line(index));
    }
    // A choice of the report page: the keyboard goes to the group, which is the first stop.
    if report_radio_of(node).is_some() {
        return Some(Focus::Stop(0));
    }
    if let Some(index) = ours_button_of(node) {
        return Some(Focus::Stop(index));
    }
    if let Some(command) = command_of(node) {
        return Some(Focus::Button(command));
    }
    node.0
        .checked_sub(TAB_FIRST)
        .and_then(|index| usize::try_from(index).ok())
        .filter(|index| *index < tabs && node.0 < ADDRESS_TEXT)
        .map(Focus::Tab)
}

/// The buttons of the toolbar, in the order they are drawn. Each is sent by one [`Command`].
pub const BUTTONS: [Command; 3] = [Command::Back, Command::Forward, Command::Reload];

/// The node of the button that sends a command. A command with no button of its own (it is a
/// key, or the address field's, or the site button's, which has a node of its own) has none. The
/// match is complete on purpose: a command that is added must be given a place here, or the
/// program does not compile.
pub fn button_node(command: Command) -> Option<NodeId> {
    match command {
        Command::Back => Some(BACK),
        Command::Forward => Some(FORWARD),
        Command::Reload => Some(RELOAD),
        Command::NewTab => Some(NEW_TAB),
        Command::FindPrevious => Some(FIND_PREVIOUS),
        Command::FindNext => Some(FIND_NEXT),
        Command::FindClose => Some(FIND_CLOSE),
        Command::ZoomReset => Some(ZOOM),
        Command::ShowBookmarks |
        Command::ShowHistory |
        Command::OpenSettings |
        Command::GoToAddress |
        Command::FocusAddress |
        Command::Cancel |
        Command::NextControl |
        Command::PreviousControl |
        Command::SwitchPane |
        Command::PressFocused |
        Command::ShowSiteInformation |
        Command::ToggleBlocking |
        Command::BookmarkPage |
        Command::ClearBrowsingData |
        Command::CloseTab |
        Command::NextTab |
        Command::PreviousTab |
        Command::ReopenTab |
        Command::NewWindow |
        Command::CloseWindow |
        Command::NewPrivateWindow |
        Command::MoveTabLeft |
        Command::MoveTabRight |
        Command::GoToTab(_) |
        Command::OpenDownloads |
        Command::GoToLastTab |
        Command::Find |
        Command::ZoomIn |
        Command::ZoomOut => None,
    }
}

/// The command that a button's node sends, if the node is a button.
pub fn command_of(node: NodeId) -> Option<Command> {
    BUTTONS
        .into_iter()
        .chain([
            Command::NewTab,
            Command::FindPrevious,
            Command::FindNext,
            Command::FindClose,
            Command::ZoomReset,
        ])
        .find(|command| button_node(*command) == Some(node))
}

/// A part of the window whose place on screen the tree reports.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Part {
    /// The tab with this number.
    Tab(usize),
    /// The label of a group of tabs.
    Group(GroupId),
    /// The mark of a private window at the left of the row.
    PrivateMark,
    /// One of the window's three buttons.
    WindowButton(WindowButton),
    Toolbar,
    /// A button of the toolbar.
    Button(Command),
    /// The site button, the number and the words beside its shape included.
    Site,
    Address,
    Page,
    /// The panel over the page's corner. It is there only while it has something to say.
    Status,
    /// The panel of the site button, its heading, and a control of it.
    Panel,
    PanelHeading,
    PanelControl(Control),
    /// The item with this number of the settings page's list. Only the items that are drawn as
    /// widgets have a place of their own.
    Settings(usize),
    /// The star in the address field.
    Star,
    /// An entry of the sidebar of the four pages.
    Side(Entry),
    /// The find bar, its field, and one of its buttons; the zoom indicator in the address field.
    Find,
    FindField,
    FindButton(Command),
    Zoom,
    /// The item with this number of the bookmarks page's list, as for the settings page.
    Bookmarks(usize),
    /// The item with this number of the history page's list, as for the bookmarks page.
    History(usize),
    /// The Enter line of the panel under the address field.
    EnterLine,
    /// The list of suggestions under the address field, and its row with this number.
    Suggestions,
    Suggestion(usize),
    /// The line under the toolbar, and its button with this number.
    Line,
    LineButton(usize),
    /// The question that a site's request brought up, its sentence and one of its answers, and
    /// the label that stands beside the site button while it is open or after a blocked request.
    Question,
    QuestionSentence,
    QuestionAnswer(Answer),
    Blocked,
    /// The card that shows a notification, and its button that closes it.
    Notification,
    NotificationClose,
    /// The menu button, the open menu, its line about an update and a control of it.
    MenuButton,
    Menu,
    MenuLine,
    MenuStop(crate::menu::Stop),
    /// The box of a page's message and a control of it.
    PageMessage,
    PageMessageStop(crate::page_message::Stop),
    /// The open drop-down list of a `<select>` and an option of it.
    SelectList,
    SelectOption(usize),
    SelectGroup(usize),
    /// The open menu of a tab and an entry of it.
    TabMenu,
    TabMenuStop(crate::tab_menu::Stop),
    /// The open menu of a group and a control of it.
    GroupMenu,
    GroupMenuStop(crate::group_menu::Stop),
    /// The downloads button, and its panel with one of its buttons by its number among the
    /// panel's stops; the page of downloads with one of its buttons by its number among the
    /// page's stops.
    Downloads,
    DownloadsPanel,
    DownloadsPanelStop(usize),
    /// The row with this number of the downloads panel.
    DownloadsPanelRow(usize),
    DownloadsPage,
    DownloadsPageStop(usize),
    /// The page of ours for a failed load, and its button with this number.
    Ours,
    OursButton(usize),
    /// The question before the last private window closes, and one of its two answers.
    CloseQuestion,
    CloseAnswer(close_question::Stop),
}

/// Where the parts are, in Iced's logical pixels from the top left of the window's content.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Physical pixels to a logical one.
    pub scale: f64,
    pub parts: HashMap<Part, Rect>,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            scale: 1.0,
            parts: HashMap::new(),
        }
    }
}

/// The tree of the page that the engine builds for an assistive tool, as far as the window's own
/// tree is concerned (issue #119).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageTree {
    /// The id the engine gave the page's tree: the window's tree hangs it from [`PAGE_GRAFT`].
    pub id: TreeId,
    /// Whether the engine has sent the first tree of the page. The keyboard cannot be put on
    /// the graft before: AccessKit stops the program when it is asked for a focus that is not
    /// there.
    pub sent: bool,
    /// Whether a page of the web is what the window shows, and not one of its own pages.
    pub shown: bool,
}

/// A group of tabs, as far as the tree and the keyboard are concerned.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupFact {
    pub id: GroupId,
    /// What stands on its label: the name, or its colour's name.
    pub name: String,
    pub folded: bool,
    /// The place of its first tab, and how many tabs it has.
    pub first: usize,
    pub count: usize,
}

impl GroupFact {
    fn has(&self, tab: usize) -> bool {
        (self.first..self.first + self.count).contains(&tab)
    }
}

/// What the window shows, as far as the tree is concerned.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The window's own three buttons, while it draws its title bar: whether it is maximised.
    pub window_buttons: Option<bool>,
    /// The star in the address field.
    pub star: Star,
    /// The find bar, while it is open (`docs/design/ux/find-and-zoom.md`, rule FP3).
    pub find: Option<FindFacts>,
    /// The zoom indicator in the address field, while the page is not at the default (rule PZ5).
    pub zoom: Option<ZoomIndicator>,
    /// The suggestions under the address field, while they are open.
    pub suggestions: Option<SuggestionList>,
    /// The bookmarks page, while a tab shows it.
    pub bookmarks: Option<BookmarksTree>,
    /// The history page, while a tab shows it.
    pub history: Option<HistoryTree>,
    /// The title of the window.
    pub title: String,
    /// Whether the window is a private one.
    pub private: bool,
    /// Whether it shows the first page of a private window.
    pub private_page: bool,
    /// The new tab page, if it shows anything that a reader can be told of.
    pub start: Option<StartTree>,
    /// The label of each tab, and the number of the active one.
    pub tabs: Vec<String>,
    pub active_tab: usize,
    /// The groups of the tabs, in the order of the row.
    pub groups: Vec<GroupFact>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Whether there is an engine to reload with.
    pub can_reload: bool,
    /// Whether the reload button is the stop button: a page is loading (NG1).
    pub stop: bool,
    pub address: String,
    /// Where the caret of the address field is, and what is selected. `None` until the window
    /// has asked its field. It is a count of characters as `field.rs` counts them, and is kept
    /// inside the address when the tree is made.
    pub caret: Option<Caret>,
    /// What the site button shows and says: its shape, the number and the words beside it, and
    /// its description.
    pub site: Button,
    /// The panel of the site button, while it is open.
    pub panel: Option<Panel>,
    /// What the panel over the page says, if it is shown.
    pub status: Option<String>,
    /// The line under the toolbar, if one is shown (`notice.rs`).
    pub line: Option<LineRow>,
    /// The page of ours that stands in the place of the engine's page for a load that failed, if
    /// one is shown (`notice.rs`). Its buttons are the stops of the page.
    pub ours: Option<Screen>,
    /// The report page, if the tab shows it (`report_page.rs`). Its stops are the stops of the
    /// page.
    pub report: Option<ReportScreen>,
    /// How many stops the page has when it is one of the window's own pages (`start_page.rs`):
    /// the keyboard goes through them where it goes through the page. None on a page of the web.
    pub page_stops: usize,
    /// The control that has the keyboard. It is always one that the window has: see
    /// [`Focus::settled`].
    pub focus: Focus,
    /// The page's own tree, once an assistive tool has asked for it. `None` for as long as none
    /// has: the engine builds nothing for nobody.
    pub page_tree: Option<PageTree>,
    /// The settings page, while a tab shows it.
    pub settings: Option<SettingsTree>,
    /// The sidebar, while a tab shows one of the four pages that have it.
    pub side: Option<Sidebar>,
    /// The question that a site's request brought up, while it is open and its tab is shown
    /// (`permission/question.rs`).
    pub question: Option<Question>,
    /// The label that stands beside the site button after a blocked request that followed a
    /// click or key press: "Location blocked" (rule PA6), or, for a page that was told that no
    /// place is chosen, "No place chosen" (rule LQ3 of `docs/design/location.md`), which opens
    /// Settings. Not while a question is open.
    pub blocked: Option<String>,
    /// The notification that a page was allowed to show, while one is shown
    /// (`notification.rs`).
    pub notification: Option<NotificationCard>,
    /// The downloads button, once the window has had a download, and its panel while it is open
    /// (`download_page.rs`).
    pub downloads: Option<DownloadBar>,
    /// The page of downloads, while the tab shows it. Its stops are the stops of the page.
    pub downloads_page: Option<DownloadScreen>,
    /// The menu, while it is open, and whether its button carries the dot.
    pub menu: Option<crate::menu::Menu>,
    pub menu_dot: bool,
    /// The drop-down list of the page's `<select>`, while it is open.
    pub select: Option<crate::select::List>,
    /// The box of the shown page's `alert`, `confirm` or `prompt`.
    pub page_message: Option<crate::page_message::Shown>,
    /// The menu of a tab, while it is open.
    pub tab_menu: Option<crate::tab_menu::TabMenu>,
    /// The menu of a group of tabs, while it is open.
    pub group_menu: Option<crate::group_menu::GroupMenu>,
    /// The question before the last private window closes on a download, while it is open, and
    /// which answer has the keyboard (rule PV5 of `docs/design/ux/windows.md`).
    pub close_question: Option<close_question::Stop>,
}

impl State {
    /// Whether the tab in this place is in a folded group, and so not in the row.
    pub fn is_folded_away(&self, tab: usize) -> bool {
        self.groups
            .iter()
            .any(|group| group.folded && group.has(tab))
    }

    /// Whether the button of a command can be pressed now.
    pub fn enabled(&self, command: Command) -> bool {
        match command {
            Command::Back => self.can_go_back,
            Command::Forward => self.can_go_forward,
            Command::Reload => self.can_reload,
            Command::NewTab |
            Command::ShowBookmarks |
            Command::ShowHistory |
            Command::OpenSettings => true,
            Command::GoToAddress |
            Command::FocusAddress |
            Command::Cancel |
            Command::NextControl |
            Command::PreviousControl |
            Command::SwitchPane |
            Command::PressFocused |
            Command::ShowSiteInformation |
            Command::ToggleBlocking |
            Command::BookmarkPage |
            Command::ClearBrowsingData |
            Command::CloseTab |
            Command::NextTab |
            Command::PreviousTab |
            Command::ReopenTab |
            Command::NewWindow |
            Command::CloseWindow |
            Command::NewPrivateWindow |
            Command::MoveTabLeft |
            Command::MoveTabRight |
            Command::GoToTab(_) |
            Command::OpenDownloads |
            Command::GoToLastTab |
            Command::Find |
            Command::ZoomIn |
            Command::ZoomOut => false,
            // The buttons of the find bar are there while it is open: the two that step have
            // something to step through when there is text in the field.
            Command::FindNext | Command::FindPrevious => self
                .find
                .as_ref()
                .is_some_and(|find| !find.query.is_empty()),
            Command::FindClose => self.find.is_some(),
            Command::ZoomReset => self.zoom.is_some(),
        }
    }
}

/// The accessibility role that AccessKit has for a role of the window's own table.
pub fn role_of(role: strings::Role) -> Role {
    match role {
        strings::Role::Button => Role::Button,
        strings::Role::TextField => Role::TextInput,
        strings::Role::Tab => Role::Tab,
        strings::Role::Status => Role::Status,
        strings::Role::Group => Role::Group,
    }
}

/// The role that a control of the table has, looked up by its name.
fn role_named(name: &str) -> Role {
    strings::CONTROLS
        .iter()
        .find(|control: &&Kind| control.name == name)
        .map_or(Role::GenericContainer, |control| role_of(control.role))
}

/// The tree of the window.
///
/// The window's tree is the only one so far. When the page is joined on (piece 5) there will be
/// more of them, which must follow this one; that is why the join takes a list of updates, with
/// the window's first.
pub fn build(state: &State, layout: &Layout) -> TreeUpdate {
    let mut window = Node::new(Role::Window);
    window.set_label(state.title.clone());
    // Everything below is in Iced's logical pixels; the window is in physical ones.
    if layout.scale != 1.0 {
        window.set_transform(Affine::scale(layout.scale));
    }
    let mut window_children = Vec::new();
    if state.private {
        window_children.push(PRIVATE_MARK);
    }
    window_children.push(TAB_LIST);
    if state.window_buttons.is_some() {
        window_children.push(TITLE_BAR);
    }
    window_children.push(TOOLBAR);
    if let Some(panel) = &state.suggestions {
        window_children.extend([ENTER_LINE, ENTER_STATUS]);
        // With no rows there is no empty list (section 4.2 of the address field).
        if !panel.rows.is_empty() {
            window_children.push(SUGGESTIONS);
        }
    }
    // The line stands between the toolbar and the page, and the page of ours is the page's
    // neighbour, where the engine's page is hidden (rule NA2 of the broken-site specification).
    if state.line.is_some() {
        window_children.push(LINE);
    }
    // The find bar is the next row, between the line and the page (rule FP2).
    if state.find.is_some() {
        window_children.push(FIND_BAR);
    }
    window_children.push(PAGE);
    if state.ours.is_some() {
        window_children.push(OURS);
    }
    if state.report.is_some() {
        window_children.push(REPORT);
    }
    if state.downloads_page.is_some() {
        window_children.push(DOWNLOADS_PAGE);
    }
    window_children.push(STATUS);
    if state.panel.is_some() {
        window_children.push(PANEL);
    }
    if state
        .downloads
        .as_ref()
        .is_some_and(|bar| bar.panel.is_some())
    {
        window_children.push(DOWNLOADS_PANEL);
    }
    if state.menu.is_some() {
        window_children.push(MENU);
    }
    if state.page_message.is_some() {
        window_children.push(MESSAGE);
    }
    if state.select.is_some() {
        window_children.push(SELECT);
    }
    if state.tab_menu.is_some() {
        window_children.push(TAB_MENU);
    }
    if state.group_menu.is_some() {
        window_children.push(GROUP_MENU);
    }
    if state.question.is_some() {
        window_children.push(QUESTION);
    }
    if state.notification.is_some() {
        window_children.push(NOTIFICATION);
    }
    if state.close_question.is_some() {
        window_children.push(CLOSE_QUESTION);
    }
    window.set_children(window_children);
    let mut nodes = vec![(WINDOW, window)];
    if state.private {
        let mut mark = Node::new(Role::Label);
        mark.set_value(strings::private::WINDOW);
        set_bounds(&mut mark, layout, Part::PrivateMark);
        nodes.push((PRIVATE_MARK, mark));
    }

    // The row of tabs. The name of each tab is the words drawn on it.
    let mut tab_list = Node::new(Role::TabList);
    tab_list.set_label(strings::TABS);
    // The size of the set is that of the tabs in sight, and the place of each tab in it is the
    // tab's, counted from zero (the adapters add one), as for the categories of the settings.
    let seen: Vec<usize> = (0..state.tabs.len())
        .filter(|index| !state.is_folded_away(*index))
        .collect();
    tab_list.set_size_of_set(seen.len());
    // The labels of the groups stand in the row before their first tab.
    let tab_nodes: Vec<NodeId> = (0..state.tabs.len())
        .flat_map(|index| {
            let label = state
                .groups
                .iter()
                .find(|group| group.first == index)
                .map(|group| node_of(Focus::Group(group.id)));
            let tab = (!state.is_folded_away(index)).then(|| node_of(Focus::Tab(index)));
            label.into_iter().chain(tab)
        })
        .collect();
    // The button that opens a tab is the last child of the list: it is at the end of the row.
    tab_list.set_children(
        tab_nodes
            .iter()
            .copied()
            .chain([NEW_TAB])
            .collect::<Vec<_>>(),
    );
    // The row of tabs is where its tabs are, from the first one's left edge to the last one's
    // right edge, and the button after them; Iced's row has no place of its own to ask for.
    let tab_places: Vec<Rect> = (0..state.tabs.len())
        .filter(|index| !state.is_folded_away(*index))
        .filter_map(|index| layout.parts.get(&Part::Tab(index)).copied())
        .chain(
            state
                .groups
                .iter()
                .filter_map(|group| layout.parts.get(&Part::Group(group.id)).copied()),
        )
        .chain(layout.parts.get(&Part::Button(Command::NewTab)).copied())
        .collect();
    if let Some(first) = tab_places.first() {
        tab_list.set_bounds(tab_places.iter().fold(*first, |row, tab| row.union(*tab)));
    }
    nodes.push((TAB_LIST, tab_list));
    let mut new_tab = Node::new(Role::Button);
    new_tab.set_label(Command::NewTab.label());
    set_bounds(&mut new_tab, layout, Part::Button(Command::NewTab));
    new_tab.add_action(Action::Click);
    new_tab.add_action(Action::Focus);
    nodes.push((NEW_TAB, new_tab));
    for group in &state.groups {
        let mut label = Node::new(Role::Button);
        label.set_label(strings::group_label_name(&group.name, group.count));
        label.set_expanded(!group.folded);
        set_bounds(&mut label, layout, Part::Group(group.id));
        label.add_action(Action::Focus);
        label.add_action(Action::Click);
        label.add_action(if group.folded {
            Action::Expand
        } else {
            Action::Collapse
        });
        nodes.push((node_of(Focus::Group(group.id)), label));
    }
    for (position, index) in seen.into_iter().enumerate() {
        let mut tab = Node::new(role_named(strings::TAB));
        let words = &state.tabs[index];
        tab.set_label(match state.groups.iter().find(|group| group.has(index)) {
            Some(group) => strings::tab_in_group(words, &group.name),
            None => words.clone(),
        });
        tab.set_selected(index == state.active_tab);
        tab.set_position_in_set(position);
        set_bounds(&mut tab, layout, Part::Tab(index));
        // A tab can take the keyboard (Tab moves to it), and says so. Choosing it, as a screen
        // reader does with the SelectionItem pattern, shows it (rule TB6).
        tab.add_action(Action::Focus);
        tab.add_action(Action::Click);
        nodes.push((node_of(Focus::Tab(index)), tab));
    }

    if let Some(maximised) = state.window_buttons {
        title_bar_nodes(&mut nodes, maximised, layout);
    }

    // The toolbar: the buttons, then the site button, then the address field (rule SB1 and the
    // order of section 9.1).
    let mut toolbar = Node::new(Role::Toolbar);
    toolbar.set_label(strings::NAVIGATION);
    set_bounds(&mut toolbar, layout, Part::Toolbar);
    let toolbar_children: Vec<NodeId> = BUTTONS
        .into_iter()
        .filter_map(button_node)
        .chain([SITE_BUTTON])
        .chain(state.blocked.is_some().then_some(BLOCKED))
        .chain([ADDRESS])
        .chain(state.zoom.map(|_| ZOOM))
        .chain([STAR])
        .chain(state.downloads.is_some().then_some(DOWNLOADS_BUTTON))
        .chain([MENU_BUTTON])
        .collect();
    toolbar.set_children(toolbar_children);
    nodes.push((TOOLBAR, toolbar));

    // The zoom indicator (rule PZ5): a button that is there while the page is not at the
    // default, named for the zoom and saying what pressing it does.
    if let Some(indicator) = state.zoom {
        let mut zoom = Node::new(Role::Button);
        zoom.set_label(indicator.name());
        zoom.set_description(indicator.description());
        zoom.add_action(Action::Click);
        zoom.add_action(Action::Focus);
        set_bounds(&mut zoom, layout, Part::Zoom);
        nodes.push((ZOOM, zoom));
    }

    // The star (rule BK1): a button named for what it does now. A page that is not kept by
    // the browser has a disabled star, which says why.
    let mut star = Node::new(Role::Button);
    star.set_label(state.star.name());
    set_bounds(&mut star, layout, Part::Star);
    if state.star.available {
        star.add_action(Action::Click);
        star.add_action(Action::Focus);
    } else {
        star.set_disabled();
        star.set_description(strings::bookmarks::STAR_NONE);
    }
    nodes.push((STAR, star));

    menu_button_node(state, layout, &mut nodes);
    for command in BUTTONS {
        let Some(id) = button_node(command) else {
            continue;
        };
        let mut button = Node::new(role_named(command.label()));
        button.set_label(if command == Command::Reload && state.stop {
            strings::broken::LOAD_STOP
        } else {
            command.label()
        });
        set_bounds(&mut button, layout, Part::Button(command));
        if state.enabled(command) {
            // A button that can be pressed can also take the keyboard. One that cannot is
            // disabled, and is skipped by Tab, as a browser skips it.
            button.add_action(Action::Click);
            button.add_action(Action::Focus);
        } else {
            button.set_disabled();
        }
        nodes.push((id, button));
    }

    // The site button (rules SA1 and SA3). Its name never changes; what it knows is in its
    // description, and the number and the words beside its shape are in the description and in
    // no node of their own. It says whether its panel is open.
    let mut site = Node::new(Role::Button);
    site.set_label(strings::BUTTON_NAME);
    if !state.site.description.is_empty() {
        site.set_description(state.site.description.clone());
    }
    site.set_expanded(state.panel.is_some());
    site.add_action(Action::Expand);
    site.add_action(Action::Collapse);
    site.add_action(Action::Click);
    site.add_action(Action::Focus);
    set_bounds(&mut site, layout, Part::Site);
    nodes.push((SITE_BUTTON, site));

    // The address field: its value, its text, the caret and the selection, and what a screen
    // reader may do to it. It can take the keyboard, have its whole value replaced (as a person
    // does by selecting everything and typing), and have its caret and selection moved.
    let characters = field::characters(&state.address);
    let runs = text_runs(&state.address, &characters);
    let mut address = Node::new(role_named(strings::ADDRESS));
    address.set_label(strings::ADDRESS);
    address.set_value(state.address.clone());
    address.set_placeholder(strings::ADDRESS_PLACEHOLDER);
    address.add_action(Action::Focus);
    address.add_action(Action::SetValue);
    address.add_action(Action::SetTextSelection);
    if let Some(caret) = state.caret {
        let caret = caret.within(characters.len());
        address.set_text_selection(TextSelection {
            anchor: text_position(caret.anchor, characters.len()),
            focus: text_position(caret.focus, characters.len()),
        });
    }
    set_bounds(&mut address, layout, Part::Address);
    address.set_children(
        (0..runs.len())
            .map(|index| NodeId(ADDRESS_TEXT + index as u64))
            .collect::<Vec<_>>(),
    );
    nodes.push((ADDRESS, address));
    for (index, mut run) in runs.into_iter().enumerate() {
        // Where each character is drawn is not known yet, so a run has the place of the whole
        // field.
        set_bounds(&mut run, layout, Part::Address);
        nodes.push((NodeId(ADDRESS_TEXT + index as u64), run));
    }

    // The page. A group named for what it is, with nothing in it until an assistive tool has
    // asked for the page's tree. Then the tree hangs below it (piece 5, issue #119).
    let mut page = Node::new(role_named(strings::PAGE));
    page.set_label(strings::PAGE);
    set_bounds(&mut page, layout, Part::Page);
    page.add_action(Action::Focus);
    let mut page_children = Vec::new();
    if state.page_tree.is_some() {
        page_children.push(PAGE_HOLDER);
    }
    if state.private_page {
        page_children.push(PRIVATE_PAGE);
        // A document of the window's own, so that a check of the tree goes into it (issue #386).
        let mut words = Node::new(Role::Document);
        words.set_label(strings::private::WINDOW);
        set_bounds(&mut words, layout, Part::Page);
        let lines: Vec<NodeId> = (0..strings::private::PAGE.len() as u64)
            .map(|line| NodeId(PRIVATE_PAGE_LINE + line))
            .collect();
        words.set_children(lines.clone());
        nodes.push((PRIVATE_PAGE, words));
        mark_own_page(&mut nodes, PRIVATE_PAGE, "about:newtab");
        for (id, (lead, rest)) in lines.into_iter().zip(strings::private::PAGE) {
            let mut line = Node::new(Role::Label);
            line.set_value(format!("{lead} {rest}"));
            set_bounds(&mut line, layout, Part::Page);
            nodes.push((id, line));
        }
    }
    if let Some(start) = &state.start {
        page_children.push(START_PAGE);
        start_nodes(start, layout, &mut nodes);
    }
    // The sidebar is read before the page it stands beside.
    if state.side.is_some() {
        page_children.push(SIDE_NAV);
    }
    if state.settings.is_some() {
        page_children.push(settings_node(0));
    }
    if state.bookmarks.is_some() {
        page_children.push(bookmarks_node(0));
    }
    if state.history.is_some() {
        page_children.push(history_node(0));
    }
    if !page_children.is_empty() {
        page.set_children(page_children);
    }
    nodes.push((PAGE, page));
    if let Some(sidebar) = &state.side {
        sidebar_nodes(sidebar, layout, &mut nodes);
    }
    if let Some(settings) = &state.settings {
        settings_nodes(settings, layout, &mut nodes);
        mark_own_page(&mut nodes, settings_node(0), strings::settings::ADDRESS);
    }
    if let Some(bookmarks) = &state.bookmarks {
        bookmarks_nodes(bookmarks, layout, &mut nodes);
        mark_own_page(&mut nodes, bookmarks_node(0), strings::bookmarks::ADDRESS);
    }
    if let Some(history) = &state.history {
        page_nodes(
            &history.items,
            HISTORY_FIRST,
            Part::History,
            layout,
            &mut nodes,
        );
        mark_own_page(&mut nodes, history_node(0), strings::history::ADDRESS);
    }
    if let Some(list) = &state.suggestions {
        suggestion_nodes(list, layout, &mut nodes);
    }
    if let Some(tree) = state.page_tree {
        let mut holder = Node::new(Role::GenericContainer);
        if !tree.shown {
            holder.set_hidden();
        }
        holder.set_children(vec![PAGE_GRAFT]);
        nodes.push((PAGE_HOLDER, holder));
        let mut graft = Node::new(Role::GenericContainer);
        graft.set_tree_id(tree.id);
        nodes.push((PAGE_GRAFT, graft));
    }

    // The status line. A polite live region: a screen reader says its text aloud when it
    // changes, without the person having to go and look. The text is a child, because that is
    // what readers announce when a live region changes.
    let mut status = Node::new(role_named(strings::STATUS));
    status.set_label(strings::STATUS);
    status.set_live(Live::Polite);
    set_bounds(&mut status, layout, Part::Status);
    match &state.status {
        Some(text) => {
            status.set_children(vec![STATUS_TEXT]);
            let mut message = Node::new(Role::Label);
            message.set_value(text.clone());
            set_bounds(&mut message, layout, Part::Status);
            nodes.push((STATUS, status));
            nodes.push((STATUS_TEXT, message));
        },
        None => nodes.push((STATUS, status)),
    }

    if let Some(panel) = &state.panel {
        panel_nodes(panel, layout, &mut nodes);
    }
    question_nodes(state, layout, &mut nodes);
    notification_nodes(state, layout, &mut nodes);
    downloads_nodes(state, layout, &mut nodes);
    if let Some(menu) = &state.menu {
        menu_nodes(menu, layout, &mut nodes);
    }
    if let Some(shown) = &state.page_message {
        page_message_nodes(shown, layout, &mut nodes);
    }
    if let Some(list) = &state.select {
        select_nodes(list, layout, &mut nodes);
    }
    if let Some(menu) = &state.tab_menu {
        tab_menu_nodes(menu, layout, &mut nodes);
    }
    if let Some(menu) = &state.group_menu {
        group_menu_nodes(menu, layout, &mut nodes);
    }
    notice_nodes(state, layout, &mut nodes);
    find_nodes(state, layout, &mut nodes);
    report_nodes(state, layout, &mut nodes);
    if state.close_question.is_some() {
        close_question_nodes(layout, &mut nodes);
    }

    TreeUpdate {
        nodes,
        tree: Some(TreeInfo {
            root: WINDOW,
            toolkit_name: Some("preck-shell on Iced".to_owned()),
            toolkit_version: Some("0.14".to_owned()),
        }),
        tree_id: TreeId::ROOT,
        // The keyboard is where the window's own idea of it says. A control that has gone (a
        // button that has just been disabled) is replaced first, so the node always exists.
        // When the page has it and the page's tree has been sent, it is on the graft, which
        // is how a reader finds it on the node of the page that has it.
        focus: keyboard_node(state),
    }
}

/// The question before closing: a modal dialog with its sentence as its name, and two buttons.
fn close_question_nodes(layout: &Layout, nodes: &mut Vec<(NodeId, Node)>) {
    let mut question = Node::new(Role::AlertDialog);
    question.set_label(strings_downloads::PRIVATE_STILL_GOING);
    question.set_modal();
    question.set_children(vec![CLOSE_KEEP, CLOSE_CANCEL]);
    set_bounds(&mut question, layout, Part::CloseQuestion);
    nodes.push((CLOSE_QUESTION, question));
    for (id, name, stop) in [
        (
            CLOSE_KEEP,
            strings_downloads::PRIVATE_KEEP,
            close_question::Stop::Keep,
        ),
        (
            CLOSE_CANCEL,
            strings_downloads::PRIVATE_CANCEL,
            close_question::Stop::Cancel,
        ),
    ] {
        let mut button = Node::new(Role::Button);
        button.set_label(name);
        button.add_action(Action::Click);
        button.add_action(Action::Focus);
        set_bounds(&mut button, layout, Part::CloseAnswer(stop));
        nodes.push((id, button));
    }
}

/// The title bar, the system menu and the three buttons.
fn title_bar_nodes(nodes: &mut Vec<(NodeId, Node)>, maximised: bool, layout: &Layout) {
    let mut bar = Node::new(Role::TitleBar);
    bar.set_children(
        [SYSTEM_MENU_BAR]
            .into_iter()
            .chain(WINDOW_BUTTONS)
            .collect::<Vec<_>>(),
    );
    let places: Vec<Rect> = WindowButton::ALL
        .into_iter()
        .filter_map(|button| layout.parts.get(&Part::WindowButton(button)).copied())
        .collect();
    if let Some(first) = places.first() {
        bar.set_bounds(places.iter().fold(*first, |all, place| all.union(*place)));
    }
    nodes.push((TITLE_BAR, bar));
    let mut menu_bar = Node::new(Role::MenuBar);
    menu_bar.set_label(strings::SYSTEM_MENU_BAR);
    menu_bar.set_children(vec![SYSTEM_MENU]);
    nodes.push((SYSTEM_MENU_BAR, menu_bar));
    let mut menu = Node::new(Role::MenuItem);
    menu.set_label(strings::SYSTEM_MENU);
    menu.add_action(Action::Click);
    nodes.push((SYSTEM_MENU, menu));
    for button in WindowButton::ALL {
        let mut node = Node::new(Role::Button);
        node.set_label(button.name(maximised));
        set_bounds(&mut node, layout, Part::WindowButton(button));
        node.add_action(Action::Click);
        node.add_action(Action::Focus);
        nodes.push((window_button_node(button), node));
    }
}

/// The node that has the keyboard in the window's tree: the control's own, or, when the page has
/// it and the page's tree is there to hold it, the node the page's tree hangs from, so that a
/// reader finds the keyboard on the element of the page that has it.
fn keyboard_node(state: &State) -> NodeId {
    // The question holds the keyboard until it is answered.
    match state.close_question {
        Some(close_question::Stop::Keep) => return CLOSE_KEEP,
        Some(close_question::Stop::Cancel) => return CLOSE_CANCEL,
        None => {},
    }
    let focus = state.focus.settled(state);
    // On the settings page the keyboard is on the item that has it, which a reader finds by name.
    if focus == Focus::Page &&
        let Some(settings) = &state.settings &&
        let Some(index) = settings.keyboard
    {
        return settings_node(index);
    }
    if focus == Focus::Page &&
        let Some(bookmarks) = &state.bookmarks &&
        let Some(index) = bookmarks.keyboard
    {
        return bookmarks_node(index);
    }
    if focus == Focus::Page &&
        let Some(history) = &state.history &&
        let Some(index) = history.keyboard
    {
        return history_node(index);
    }
    // A stop of the page of ours is one of its buttons, and a stop of the report page is one of
    // its controls.
    if let Focus::Stop(index) = focus &&
        (state
            .start
            .as_ref()
            .is_some_and(|page| index < page.stops.len() + page.closed.len()) ||
            state
                .ours
                .as_ref()
                .is_some_and(|screen| index < screen.buttons.len()) ||
            state
                .report
                .as_ref()
                .is_some_and(|screen| index < screen.stops.len()))
    {
        return ours_button_node(index);
    }
    match state.page_tree {
        Some(tree) if focus == Focus::Page && tree.shown && tree.sent => PAGE_GRAFT,
        _ => node_of(focus),
    }
}

fn set_bounds(node: &mut Node, layout: &Layout, part: Part) {
    if let Some(rect) = layout.parts.get(&part) {
        node.set_bounds(*rect);
    }
}

/// The text of a field as AccessKit wants it: runs of text, each with the length of every
/// character and with where its words start. There is always at least one run, an empty one for
/// an empty field.
fn text_runs(text: &str, characters: &[u8]) -> Vec<Node> {
    let mut runs = Vec::new();
    let mut offset = 0;
    let mut previous: Option<char> = None;
    for lengths in characters.chunks(RUN) {
        let bytes: usize = lengths.iter().map(|length| usize::from(*length)).sum();
        let value = text.get(offset..offset + bytes).unwrap_or_default();
        offset += bytes;

        // A word starts after a space or after one of the marks that divide an address.
        let divides = |character: char| character.is_whitespace() || "/.:?&=#".contains(character);
        let mut word_starts = Vec::new();
        let mut at = 0;
        for (index, length) in lengths.iter().enumerate() {
            let character = value.get(at..at + usize::from(*length)).unwrap_or_default();
            at += usize::from(*length);
            let starts = match previous {
                None => true,
                Some(before) => divides(before) && !character.starts_with(divides),
            };
            if starts {
                word_starts.push(index as u8);
            }
            previous = character.chars().last().or(previous);
        }

        let mut run = Node::new(Role::TextRun);
        run.set_value(value);
        run.set_character_lengths(lengths.to_vec());
        run.set_word_starts(word_starts);
        runs.push(run);
    }
    if runs.is_empty() {
        let mut run = Node::new(Role::TextRun);
        run.set_value("");
        run.set_character_lengths(Vec::new());
        run.set_word_starts(Vec::new());
        runs.push(run);
    }
    runs
}

/// The place of the `character`th character of a field of `length` characters, as the run it is
/// in and its number within that run. The place after the last character is in the last run.
pub fn text_position(character: usize, length: usize) -> TextPosition {
    let character = character.min(length);
    let last_run = length.saturating_sub(1) / RUN;
    let run = (character / RUN).min(last_run);
    TextPosition {
        node: NodeId(ADDRESS_TEXT + run as u64),
        character_index: character - run * RUN,
    }
}

/// The number of the character that `position` is at, counted from the start of the field, if
/// the position is in the address field's text.
pub fn character_of(position: TextPosition) -> Option<usize> {
    let run = usize::try_from(position.node.0.checked_sub(ADDRESS_TEXT)?).ok()?;
    Some(run * RUN + position.character_index)
}

/// The caret and selection that an assistive tool asked for, if both ends are in the address
/// field's text. They are kept inside the text of `length` characters.
pub fn caret_asked(selection: TextSelection, length: usize) -> Option<Caret> {
    Some(
        Caret {
            anchor: character_of(selection.anchor)?,
            focus: character_of(selection.focus)?,
        }
        .within(length),
    )
}

/// The controls of [`strings::CONTROLS`] that the tree has no node for, by name: no node of the
/// control's role, or, for a control whose name is fixed, none with that name. The self-check
/// of the window runs this on the tree of the live window, and so do the tests.
pub fn missing_controls(update: &TreeUpdate) -> Vec<&'static str> {
    strings::CONTROLS
        .iter()
        .filter(|control| {
            let role = role_of(control.role);
            !update.nodes.iter().any(|(_, node)| {
                node.role() == role &&
                    node.label().is_some_and(|label| {
                        // A tab is named for the words on it, not for its kind.
                        !label.is_empty() &&
                            (control.role == strings::Role::Tab || label == control.name)
                    })
            })
        })
        .map(|control| control.name)
        .collect()
}

/// The tree as indented text, one node to a line: the name and the role of each. For the
/// self-check's report and for messages when a test fails.
pub fn outline(update: &TreeUpdate) -> String {
    let nodes: HashMap<NodeId, &Node> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let mut out = String::new();
    if let Some(info) = &update.tree {
        outline_node(&nodes, info.root, 0, &mut out);
    }
    out
}

fn outline_node(nodes: &HashMap<NodeId, &Node>, id: NodeId, depth: usize, out: &mut String) {
    let Some(node) = nodes.get(&id) else {
        return;
    };
    out.push_str(&"  ".repeat(depth));
    out.push_str(&format!("{:?}", node.role()));
    if let Some(label) = node.label() {
        out.push_str(&format!(" {label:?}"));
    }
    if let Some(value) = node.value() {
        out.push_str(&format!(" value={value:?}"));
    }
    if node.is_disabled() {
        out.push_str(" (disabled)");
    }
    out.push('\n');
    for child in node.children() {
        outline_node(nodes, *child, depth + 1, out);
    }
}
