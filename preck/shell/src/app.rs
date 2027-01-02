// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The window: the state of one of Iced's windows, with its part of the engine inside it.
//! `app/windows.rs` holds the windows and hands each its messages.
//!
//! The picture of the page comes from [`Engine::take_frame`] as RGBA pixels, becomes an Iced
//! image, and is drawn by [`PageView`]. Everything in this file runs on the main thread, where
//! the engine was made.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use accesskit::{Action as AccessAction, ActionData, ActionRequest, Rect, TextSelection, TreeId};
use dpi::PhysicalSize;
use iced::advanced::image::Handle;
use iced::advanced::input_method;
use iced::advanced::widget::operation::{Outcome, Scrollable, TextInput};
use iced::advanced::widget::{self, Operation};
use iced::futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::widget::{
    Space, Stack, button, container, mouse_area, operation, row, scrollable, text, text_editor,
    text_input, tooltip,
};
use iced::window::{self, Screenshot};
use iced::{
    Element, Fill, Point, Rectangle, Size, Subscription, Task, event, exit, keyboard, mouse,
    system, theme, touch,
};
use preck_blocker::hook::Hook;
use preck_blocker::{Blocker, Named, Source, State};
use tempfile::TempDir;
use url::Url;

use crate::access::{self, Layout, Part};
use crate::address::{AddressError, parse_address, refused_line};
use crate::backdrop::Backdrop;
use crate::blocked_days::{self, BlockedDays};
use crate::bookmarks::describe::{self as bookmarks_describe, Item as BookmarkItem};
use crate::bookmarks::page::{
    Kept as BookmarkKept, Key as BookmarkKey, OpenAt as BookmarkOpenAt, Page as BookmarkPage,
    Stop as BookmarkStop,
};
use crate::bookmarks::store::Store as BookmarkStore;
use crate::bridge::{self, FromPlatform};
use crate::broken::line;
use crate::broken::report::{self as report_rules, Problem, Tick};
use crate::check::{Action, BOA, Observed, PAGE_TWO, Script, compiles_wasm, page_one};
use crate::cli::Options;
use crate::commands::{Command, Key, Shortcut};
use crate::download_manager::Manager as Downloads;
use crate::engine::{Engine, Held, PageButton, PageWheel, PermissionAsk, forget_websites};
use crate::field::{self, Caret};
use crate::focus::{self, Cause, Focus, QuestionStop};
use crate::history::describe::{self as history_describe, Item as HistoryItem};
use crate::history::page::{Key as HistoryKey, Page as HistoryPage, Stop as HistoryStop};
use crate::history::store::Store as HistoryStore;
use crate::keys::{self, Decision, Owner, PageKeys};
use crate::loading::{self, Load};
use crate::notice::{self, LinePressed, PageNotice, Pressed as NoticePressed};
use crate::notification::Notifications;
use crate::page::Secret;
use crate::page_tree::{PageFacts, Reader};
use crate::page_view::{InputField, PageEvent, PageView};
use crate::paint::Paint;
use crate::panel::{Control, Row};
use crate::permission::{
    Answer as PermissionAnswer, Closed as PermissionClosed, Form, Outcome as PermissionOutcome,
    Permissions, Pressed as AnswerPressed,
};
use crate::press_watch::watch;
use crate::report_page::{self, Pressed as ReportPressed, ReportPage, Stop as ReportStop};
use crate::settings::describe::{
    self as settings_describe, Act as SettingsAct, Item as SettingsItem,
};
use crate::settings::page::{
    Key as SettingsKey, OpenAt, Page as SettingsPage, Stop as SettingsStop,
};
use crate::settings::profile::Context as SettingsContext;
use crate::settings::window::{self as settings_window, Loaded};
use crate::sidebar::{Scrolls, Stands, scrolled_by};
use crate::site_state::{PageSite, Pressed, Seen, SiteState};
use crate::sites::Tile;
use crate::start_page::{self, Choice, Choices, StartPage, Stop};
use crate::stats::Stats;
use crate::suggest::{self as address_suggest, OpenTab, Panel as Suggestions};
use crate::surfaces::Surfaces;
use crate::switch::{Blocker as SwitchBlocker, Profile};
use crate::tab::group::GroupId;
use crate::tab::saved::SavedTabs;
use crate::tab::{Content, REPORT_ADDRESS, Tab, TabId, Tabs};
use crate::tab_row::Hand;
use crate::watch::watched;
use crate::{
    appearance, bookmarks, bookmarks_view, check_tabs, check_typing, download_view, fonts,
    group_view, history, history_view, licences, limit, look, menu_view, new_tab_view, notice_view,
    notification_view, private_mark, question_view, report_view, settings_view, sidebar_view,
    site_view, start_view, strings, suggest_view, tab_view,
};

mod address;
mod autoscroll;
mod bookmarks_page;
#[cfg(test)]
mod card_tests;
mod chrome;
mod colour;
mod command;
mod downloads;
#[cfg(test)]
mod embedded_tests;
mod events;
mod files;
mod find;
mod focus_keys;
mod group_menu;
mod history_page;
#[cfg(test)]
mod kept_tests;
#[cfg(test)]
mod keyboard_tests;
#[cfg(test)]
mod large_list_tests;
mod location;
mod menu;
mod motion;
mod moved;
mod new_tab;
#[cfg(test)]
mod new_tabs_tests;
mod notices;
mod open_tabs;
mod page_area;
mod page_input;
mod page_menu;
mod page_message;
mod permissions;
mod places;
mod private;
#[cfg(test)]
mod private_tests;
mod program;
mod pump;
#[cfg(test)]
mod question_tests;
mod report;
#[cfg(test)]
mod restart_tests;
pub(crate) mod reveal;
#[cfg(test)]
mod row_menu_tests;
#[cfg(test)]
mod scrolled_places_tests;
mod select;
mod settings_page;
#[cfg(test)]
mod shown_site_tests;
mod sidebar;
mod site_panel;
mod sites;
mod smooth;
mod startup;
mod tab_drag;
mod tab_menu;
mod tabs;
mod tile_edit;
mod tree;
mod view;
mod windows;
mod zoom;

use self::chrome::{Chrome, ChromeMessage};
use self::program::Program;
use self::tabs::follow_pointer;
use self::view::{command_button, field_ring};
use crate::title_bar::WindowButton;
use crate::window_kind::WindowKind;
use crate::{frame, pointer_place, screen, title_bar_view};

/// How long the self-check may take before it counts as failed.
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);

/// How many redraws of the whole window `--stats` times, after the self-check.
const BENCH_ROUNDS: u32 = 30;

/// The timing of redraws, in progress.
#[derive(Default)]
struct Bench {
    /// When the redraw that is being timed was asked for.
    started: Option<Instant>,
    rounds: u32,
}

/// The id of the address field, so that a command can put the focus in it.
const ADDRESS_ID: &str = "address";

// The ids of the other parts of the window whose place the accessibility tree reports. Iced's
// buttons and text do not pass an id to a survey, so each is wrapped in a container that has one.
const TOOLBAR_ID: &str = "toolbar";
const PAGE_ID: &str = "page";
const STATUS_ID: &str = "status";

/// The parts whose place is asked for, each with the id it has in Iced.
fn surveyed_parts(
    tabs: usize,
    groups: impl Iterator<Item = GroupId>,
    panel: Option<&crate::panel::Panel>,
    settings: usize,
) -> Vec<(widget::Id, Part)> {
    let mut parts = vec![
        (widget::Id::new(TOOLBAR_ID), Part::Toolbar),
        (widget::Id::new(ADDRESS_ID), Part::Address),
        (widget::Id::new(site_view::BUTTON_ID), Part::Site),
        (widget::Id::new(PAGE_ID), Part::Page),
        (widget::Id::new(STATUS_ID), Part::Status),
    ];
    if let Some(panel) = panel {
        parts.push((widget::Id::new(site_view::PANEL_ID), Part::Panel));
        parts.push((widget::Id::new(site_view::HEADING_ID), Part::PanelHeading));
        for control in panel.controls() {
            parts.push((site_view::control_id(control), Part::PanelControl(control)));
        }
    }
    for command in access::BUTTONS {
        parts.push((widget::Id::new(command.name()), Part::Button(command)));
    }
    parts.push((tab_view::new_tab_id(), Part::Button(Command::NewTab)));
    parts.push((widget::Id::new(private_mark::ID), Part::PrivateMark));
    for button in WindowButton::ALL {
        parts.push((title_bar_view::id(button), Part::WindowButton(button)));
    }
    for index in 0..tabs {
        parts.push((tab_view::tab_id(index), Part::Tab(index)));
    }
    for group in groups {
        parts.push((group_view::label_id(group), Part::Group(group)));
    }
    for index in 0..settings {
        parts.push((settings_view::item_id(index), Part::Settings(index)));
    }
    parts
}

/// What a look at the window found: where its parts are, and where the caret of the address
/// field is.
#[derive(Clone, Debug, Default)]
struct Surveyed {
    parts: HashMap<Part, Rect>,
    /// `None` if the window has no address field to ask (or `watch.rs` did not answer).
    caret: Option<Caret>,
    /// What the window showed when the look was asked for.
    of: Option<Box<access::State>>,
    /// The number of the look, counted from 1 in the order in which the looks were asked for.
    look: u64,
}

/// A part that scrolls with places of the tree in it, besides the pages, the column of the
/// sidebar, a site's question and the row of tabs, which have fields of their own in [`Survey`].
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Area {
    DownloadsPanel,
    Menu,
    TabMenu,
    GroupMenu,
    SitePanel,
    Report,
    Select,
    PageMessage,
}

impl Area {
    const ALL: [Area; 8] = [
        Area::PageMessage,
        Area::Select,
        Area::DownloadsPanel,
        Area::Menu,
        Area::TabMenu,
        Area::GroupMenu,
        Area::SitePanel,
        Area::Report,
    ];

    /// The id of what scrolls.
    fn id(self) -> widget::Id {
        match self {
            Area::DownloadsPanel => widget::Id::new(download_view::PANEL_SCROLL_ID),
            Area::Menu => widget::Id::new(menu_view::SCROLL_ID),
            Area::Select => widget::Id::new(crate::select_view::SCROLL_ID),
            Area::TabMenu => widget::Id::new(crate::tab_menu_view::SCROLL_ID),
            Area::GroupMenu => widget::Id::new(crate::group_menu_view::SCROLL_ID),
            Area::SitePanel => widget::Id::new(site_view::SCROLL_ID),
            Area::Report => report_view::scroll_id(),
            Area::PageMessage => widget::Id::new(page_message::SCROLL_ID),
        }
    }

    /// The area that a part stands in, if it is one of these.
    fn of(part: Part) -> Option<Area> {
        match part {
            Part::DownloadsPanelStop(_) | Part::DownloadsPanelRow(_) => Some(Area::DownloadsPanel),
            Part::MenuLine | Part::MenuStop(_) => Some(Area::Menu),
            Part::SelectOption(_) | Part::SelectGroup(_) => Some(Area::Select),
            Part::TabMenuStop(_) => Some(Area::TabMenu),
            Part::GroupMenuStop(_) => Some(Area::GroupMenu),
            Part::PanelHeading | Part::PanelControl(_) => Some(Area::SitePanel),
            // The page of a failed load has the same parts, and does not scroll.
            Part::Ours | Part::OursButton(_) => Some(Area::Report),
            // The buttons of the box do not scroll.
            Part::PageMessageStop(
                crate::page_message::Stop::Field | crate::page_message::Stop::Tick,
            ) => Some(Area::PageMessage),
            _ => None,
        }
    }
}

/// Walks Iced's widgets and notes where each of the parts that have an id is. Iced's own widgets
/// know their place and say nothing about their name or role, so this is all the accessibility
/// tree takes from Iced (`docs/design/accessibility-route.md`, section 5.2), apart from the
/// caret of the address field, which `watch.rs` has to read out of the field itself.
struct Survey {
    wanted: Vec<(widget::Id, Part)>,
    found: Surveyed,
    /// The items of the settings page that stand in the part that scrolls.
    scrolled: std::collections::HashSet<usize>,
    /// How far that part has scrolled: Iced reports the places of what is in it as if it had
    /// not, and draws it moved.
    scroll: f32,
    /// The same for the column of the sidebar, with the items of the settings page that stand
    /// in it.
    side_scroll: f32,
    side_items: std::collections::HashSet<usize>,
    /// Whether the sidebar is rows that scroll with the page.
    narrow: bool,
    /// The same for the row of tabs, which scrolls sideways when they do not fit.
    tab_scroll: f32,
    /// The same for a site's question, which scrolls in a low window.
    question_scroll: f32,
    /// The same for each [`Area`] that Iced has told of.
    areas: HashMap<Area, f32>,
}

impl Survey {
    fn note(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        let Some(id) = id else {
            return;
        };
        for (wanted, part) in &self.wanted {
            if wanted == id {
                let stands = match part {
                    Part::Side(_) => Some(Stands::Column),
                    Part::Settings(index) if self.side_items.contains(index) => {
                        Some(Stands::Column)
                    },
                    Part::Settings(index) | Part::Bookmarks(index) | Part::History(index) => {
                        Some(if self.scrolled.contains(index) {
                            Stands::Main
                        } else {
                            Stands::Above
                        })
                    },
                    Part::DownloadsPage => Some(Stands::Above),
                    Part::DownloadsPageStop(_) => Some(Stands::Main),
                    _ => None,
                };
                let moved = match stands.and_then(|stands| scrolled_by(stands, self.narrow)) {
                    Some(Scrolls::Column) => self.side_scroll,
                    Some(Scrolls::Page) => self.scroll,
                    None => 0.0,
                };
                let moved = match part {
                    Part::QuestionSentence | Part::QuestionAnswer(_) => self.question_scroll,
                    _ => moved,
                };
                let moved = Area::of(*part)
                    .and_then(|area| self.areas.get(&area).copied())
                    .unwrap_or(moved);
                let moved_x = match part {
                    Part::Tab(_) | Part::Group(_) => self.tab_scroll,
                    _ => 0.0,
                };
                self.found.parts.insert(
                    *part,
                    Rect {
                        x0: f64::from(bounds.x - moved_x),
                        y0: f64::from(bounds.y - moved),
                        x1: f64::from(bounds.x + bounds.width - moved_x),
                        y1: f64::from(bounds.y + bounds.height - moved),
                    },
                );
            }
        }
    }
}

impl Operation<Surveyed> for Survey {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Surveyed>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        self.note(id, bounds);
    }

    /// A part that scrolls, which Iced asks about before what is in it.
    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        _bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: iced::Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&widget::Id::new(settings_view::MAIN_ID)) ||
            id == Some(&widget::Id::new(bookmarks_view::MAIN_ID)) ||
            id == Some(&widget::Id::new(history_view::MAIN_ID)) ||
            id == Some(&widget::Id::new(download_view::MAIN_ID))
        {
            self.scroll = translation.y;
        }
        if id == Some(&widget::Id::new(sidebar_view::SIDE_ID)) {
            self.side_scroll = translation.y;
        }
        if id == Some(&widget::Id::new(question_view::SCROLL_ID)) {
            self.question_scroll = translation.y;
        }
        if id == Some(&tab_view::scroll_id()) {
            self.tab_scroll = translation.x;
        }
        if let Some(area) = Area::ALL.into_iter().find(|area| id == Some(&area.id())) {
            self.areas.insert(area, translation.y);
        }
    }

    fn text_input(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        _state: &mut dyn TextInput,
    ) {
        self.note(id, bounds);
    }

    /// The caret, which `watch.rs` offers after the address field has answered.
    fn custom(&mut self, id: Option<&widget::Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if id == Some(&widget::Id::new(ADDRESS_ID)) &&
            let Some(caret) = state.downcast_ref::<Caret>()
        {
            self.found.caret = Some(*caret);
        }
    }

    fn finish(&self) -> Outcome<Surveyed> {
        Outcome::Some(self.found.clone())
    }
}

/// Moves the caret of the address field, or selects part of its text. Iced lets an operation do
/// this and not read it back (`watch.rs` does that).
struct Select {
    caret: Caret,
}

impl<T> Operation<T> for Select {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn text_input(
        &mut self,
        id: Option<&widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn TextInput,
    ) {
        if id != Some(&widget::Id::new(ADDRESS_ID)) {
            return;
        }
        if self.caret.is_collapsed() {
            state.move_cursor_to(self.caret.focus);
        } else {
            // The end that stays first, then the end that moves, as Iced's own field keeps them.
            state.select_range(self.caret.anchor, self.caret.focus);
        }
    }
}

/// What the window has told the accessibility interface of the system, and what it needs to.
#[derive(Default)]
struct Access {
    /// The window, once Iced has opened it.
    window: Option<window::Id>,
    /// Whether an adapter is attached to the window. Without one nothing here is done.
    attached: bool,
    /// Where the parts of the window were, the last time they were looked for.
    parts: HashMap<Part, Rect>,
    /// Where the caret of the address field was, the last time it was looked for.
    caret: Option<Caret>,
    /// What the window showed when its parts were last looked for. A change of it is the reason
    /// to look again. It never holds the caret: only a look finds that.
    surveyed: Option<access::State>,
    /// What the window showed when the look that was last answered was asked for.
    answered: Option<Box<access::State>>,
    /// The number of the last look that was asked for, and the highest one that was answered.
    /// Answers need not come in the order of the looks.
    looks: u64,
    answered_look: u64,
    /// How many times in a row a look has been made again because it did not find every item of
    /// the page of settings.
    survey_retries: u8,
    /// What the tree was last made from.
    published: Option<(access::State, Layout)>,
    /// What became of the last trees handed over.
    handed_over: Option<bridge::Published>,
    /// The id of the page's tree, once an assistive tool has asked and the engine was told to
    /// build it. Until then it is `None`, and the engine has built nothing (issue #119).
    page_tree: Option<TreeId>,
    /// Whether the engine's first tree of the page has been handed over.
    page_sent: bool,
    /// AccessKit's reader, given what the adapter is given. Only the self-check has one: it is
    /// how it finds what a screen reader would find on systems that have no adapter.
    reader: Option<Reader>,
}

/// The exit code the program should end with, set by the self-check.
static EXIT_CODE: AtomicI32 = AtomicI32::new(0);

/// The code for the program to end with.
pub fn exit_code() -> i32 {
    EXIT_CODE.load(Ordering::Relaxed)
}

// The engine wakes the window from its own threads. The wake-ups go through one channel, made
// before the engine starts and read by the subscription below.
static WAKE_SENDER: OnceLock<UnboundedSender<()>> = OnceLock::new();
static WAKE_RECEIVER: Mutex<Option<UnboundedReceiver<()>>> = Mutex::new(None);
/// Set while a wake-up is on its way, so that a burst of them is one message.
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

fn wake() {
    if !WAKE_PENDING.swap(true, Ordering::SeqCst) &&
        let Some(sender) = WAKE_SENDER.get()
    {
        let _ = sender.unbounded_send(());
    }
}

/// How long "Page loaded" stays where it is said, before the window forgets the load.
const LOADED_SHOWN: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
enum Message {
    /// The engine has something for the window to do.
    Wake,
    /// The moving line takes a step, and a load that ended is forgotten after a while.
    LoadStep,
    /// Time passes, while the self-check runs.
    Tick,
    /// What happens in a run of `--check-smooth` (`app/smooth.rs`).
    Smooth(smooth::SmoothEvent),
    AddressEdited(String),
    /// A button, a key or the self-check asks for a command.
    Command(Command),
    /// Enter was pressed in the address field.
    AddressSubmitted,
    /// A key was pressed or let go. The window takes it as `Key`, `Chord` and `PageKey`.
    Keyboard(keyboard::Event),
    /// A button was clicked: the keyboard goes to it, and its command is run.
    Pressed(Command),
    /// The site button was pressed: the panel opens, or closes if it was open.
    SiteButton,
    /// A control of the panel was pressed.
    PanelPressed(Control),
    /// A click outside the panel, which closes it and does nothing else (section 9.3).
    ClosePanel,
    /// The system asks for the window to be closed.
    CloseRequested,
    /// An answer of the question before closing (`app/private.rs`).
    CloseQuestion(crate::close_question::Stop),
    /// A key was pressed that may be a shortcut.
    Key(Shortcut),
    /// A key was pressed or released: the page has it if the keyboard is on the page and the key
    /// is not the window's (issue #331).
    PageKey(keyboard::Event),
    /// The system's input method composed or committed some text.
    PageIme(input_method::Event),
    /// The left button was pressed on a part of the window that is not the question, such as the
    /// toolbar: the question closes (rule PK9).
    OutsideQuestion,
    /// The left mouse button was pressed somewhere in the window.
    MousePressed,
    /// Any mouse button, or a finger, went down: the ring of the keyboard goes.
    PointerDown,
    /// Whether Iced's address field has the keyboard, which is its own doing when it is clicked.
    AddressFocused(bool),
    /// A key was pressed or released, or a mouse button was: whatever it did to the address
    /// field's caret, the window looks at it again.
    Input,
    /// A choice of the welcome page was ticked or cleared.
    Choose(Choice),
    /// "Continue" on the welcome page.
    Proceed,
    /// Something of the tiles of the new tab page.
    Tiles(crate::sites::edit::Said),
    /// A page of "Recently closed" on the new tab page, by its number there.
    ReopenClosed(usize),
    /// The search field and "Customise this page" of the new tab page.
    NewTab(crate::new_tab_view::NewTabSaid),
    /// Whether the search field of the new tab page has Iced's keyboard after a click.
    SearchFocused(bool),
    /// The window has had its size for a moment, after this many changes of it.
    SizeRested(u64),
    /// A button of a page of ours (a failed load, a warning) was pressed, by its number.
    NoticePressed(usize),
    /// The field for the proxy's password was written in.
    ProxyPassword(Secret),
    /// Whether that field has the keyboard, after a press of the mouse.
    ProxyPasswordFocused(bool),
    /// A choice of "What goes wrong?" on the report page was made with the pointer.
    ReportChoose(Problem),
    /// A tick of the report page was set or cleared with the pointer.
    ReportTick(Tick),
    /// The description on the report page was written in.
    ReportDescribe(String),
    /// Something was done to the report's text: it can be read and selected, not written in.
    ReportEdit(text_editor::Action),
    /// A button of the report page was pressed with the pointer, by its number.
    ReportPressed(usize),
    /// Whether Iced's field for the description has the keyboard, which is its own doing when it
    /// is clicked.
    DescribeFocused(bool),
    /// A button of the line under the toolbar was pressed, by its number.
    LinePressed(usize),
    /// An answer of the question that a site's request brought up was pressed.
    QuestionAnswer(PermissionAnswer),
    /// A picture has shown the site's question, as it appeared the time with this number: its
    /// half second starts (rule PQ10).
    QuestionSeen(u64),
    /// A site's question has scrolled.
    QuestionScrolled,
    /// A page's message box has scrolled, in a low window.
    PageMessageScrolled,
    /// The label that stands beside the site button while a question is open was pressed: the
    /// keyboard goes into the question (rule PK2).
    QuestionLabel,
    /// The label "Location blocked" was pressed: the panel opens, on the row of that kind.
    BlockedLabel,
    /// "Close" on the card that shows a notification was pressed.
    NotificationClose,
    Page(PageEvent),
    /// Physical pixels to a logical one.
    Scale(f32),
    /// The window was given this width, in logical pixels.
    Width(f32, f32),
    /// Whether the window is minimised (issue #990).
    Minimised(bool),
    /// The window has the keyboard.
    WindowFocused,
    /// The window has lost the keyboard: it may have been minimised.
    WindowUnfocused,
    Screenshot(Screenshot),
    /// Iced has opened the window.
    Opened(window::Id),
    /// The adapter was attached to the window (`true`), there is none on this system (`false`),
    /// or attaching it failed.
    AccessAttached(Result<bool, String>),
    /// The system's file window, opened by the form of import, was closed: with the place of the
    /// file that was chosen, or with none.
    FileChosen(Option<String>),
    /// Where the parts of the window are, and the address field's caret.
    Surveyed(Surveyed),
    /// The system's accessibility interface asked for something.
    Platform(FromPlatform),
    /// The system says whether it is set to light or to dark colours.
    SystemMode(theme::Mode),
    /// The system's contrast theme was switched on, off, or changed, or whether it asks for keyboard
    /// cues or less motion did. Only Windows has one to
    /// read (`appearance.rs`), so elsewhere nothing sends this.
    #[cfg_attr(not(windows), allow(dead_code))]
    SystemContrast(Option<look::SystemColours>, bool, bool, bool),
    /// Something on the settings page was pressed or chosen with the pointer.
    SettingsAct(SettingsAct),
    /// A press on an entry of the sidebar of the four pages.
    SidePressed(crate::sidebar::Entry),
    /// A key that only the settings page uses: an arrow, Alt+Down, Ctrl+F, text, Backspace.
    SettingsInput(SettingsInput),
    /// Every press of a key with its modifiers, written as the table of commands writes it
    /// (`Ctrl+,`): for the keys that a person gave a command, and for the row of the settings
    /// page that waits for new keys.
    Chord(String),
    /// The star in the address field was pressed with the pointer.
    StarPressed,
    /// A stop of the bookmarks page was pressed or clicked.
    BookmarksAct(BookmarkStop),
    /// A stop of the history page was pressed or clicked.
    HistoryAct(HistoryStop),
    /// A press outside the open menu of a bookmark's row.
    BookmarksMenuClose,
    /// A press outside the open menu of a history row.
    HistoryMenuClose,
    /// A row of the address field's suggestions was clicked, by its number.
    SuggestionPressed(usize),
    /// A press began in the panel under the address field.
    SuggestionsHeld,
    /// A press is over: the left button was let go, or a finger left the screen.
    SuggestionsLet,
    /// Half a second has gone by since the field was typed in this many times.
    TypingPaused(u64),
    /// The pointer moved over the row of tabs, this far from its left edge.
    TabsMoved(Point),
    /// The left button was pressed on a tab: it is shown, and a drag may begin.
    TabsPressed,
    /// The left button was let go over the row of tabs.
    TabsReleased,
    /// The middle button was let go over the row of tabs: the tab under it closes.
    TabsMiddle,
    /// The pointer left the row of tabs.
    TabsLeft,
    /// A dragged tab has been held on another tab or a label for half a second (`app/tab_drag.rs`).
    TabHeld(u64),
    /// A picture was made while the row of tabs scrolls under a held tab.
    DragScroll(std::time::Instant),
    /// The time that a page had to hand over a picture to copy is over (`app/page_menu.rs`).
    PictureWaitOver,
    /// The window's own title bar was used, or something about it changed (`chrome.rs`).
    Chrome(ChromeMessage),
    /// The left button was let go, wherever the pointer is (or over the row of tabs, which says
    /// so in the order of the press): a drag of a tab ends.
    PointerReleased,
    /// Where the pointer is in the window, listened for while the button is held that was
    /// pressed on the row of tabs.
    PointerAt(Point),
    /// The row of tabs scrolled, this far.
    TabsScrolled(f32),
    /// The button on the tab with this number was pressed.
    CloseTab(usize),
    /// The text of the find bar's field was changed (`find.rs`).
    FindEdited(String),
    /// Whether Iced's find field has the keyboard, which is its own doing when it is clicked.
    FindFocused(bool),
    /// Ctrl was pressed or let go, which turns the wheel into zoom (`zoom.rs`).
    ModifiersHeld {
        ctrl: bool,
        shift: bool,
    },
    /// The downloads button was pressed: the panel opens, or closes if it was open.
    DownloadsButton,
    /// A button of the downloads panel was pressed, by its number among the panel's stops.
    DownloadsPanelPressed(usize),
    /// A button of the page of downloads was pressed, by its number among the page's stops.
    DownloadsPagePressed(usize),
    /// A press outside the open menu of a row of downloads.
    DownloadsMenuClose,
    /// A click outside the downloads panel, which closes it and does nothing else.
    CloseDownloads,
    /// The menu button was pressed with the pointer: the menu opens, or closes.
    MenuButton,
    /// A control of the menu was pressed with the pointer.
    MenuPressed(crate::menu::Stop),
    /// A click outside the menu, which closes it.
    CloseMenu,
    /// A click on the menu that is on none of its controls.
    InMenu,
    /// The right button was pressed on the row of tabs.
    TabsContext,
    /// An entry of the menu of a tab was pressed.
    /// An option of the drop-down list of the page's `<select>` was pressed, the list was
    /// scrolled, and a press beside it (`app/select.rs`).
    SelectPressed(usize),
    SelectScrolled(f32),
    LeaveSelect,
    /// The system's file window for the request with this number was closed.
    FilesChosen(u64, Option<Vec<std::path::PathBuf>>),
    /// The system's colour dialog for the request with this number was closed.
    #[cfg_attr(
        not(windows),
        expect(dead_code, reason = "only Windows has the dialog")
    )]
    ColourChosen(u64, Option<[u8; 3]>),
    /// A colour of the window's own box for a colour field was pressed.
    PageMessageSwatch(u8),
    /// The box of a page's message (`app/page_message.rs`): answered with OK or Cancel, typed
    /// into, ticked, and a press on the page beside it.
    PageMessageAnswer(bool),
    PageMessageTyped(String),
    PageMessageTicked,
    PageMessageBeside,
    /// Whether the field of a `prompt` has the keyboard (`app/page_message.rs`).
    PageMessageFocused(bool),
    TabMenuPressed(crate::tab_menu::Stop),
    /// A click outside the menu of a tab, which closes it.
    CloseTabMenu,
    /// What was closed, and kept under this number to be seen going, has gone.
    Gone(u64),
    /// What slides in, of this kind, has come.
    Came(u64),
    /// A colour or an entry of the menu of a group was pressed.
    GroupMenuPressed(crate::group_menu::Stop),
    /// The text of the field "Group name" was changed.
    GroupNamed(String),
    /// Whether the field "Group name" has the keyboard, after a click.
    GroupNameFocused(bool),
}

/// What the settings page takes from the keyboard besides the keys of the commands table.
#[derive(Clone, Debug)]
enum SettingsInput {
    Key(SettingsKey),
    Text(String),
    Backspace,
}

/// What the window keeps for a tab that is not shown: what its page counted and was told, its
/// line, and what it asked and was not answered. The tab that is shown has the same in the
/// window's own fields; showing another tab swaps them ([`App::take_live`], [`App::put_live`]).
/// A tab that is not shown goes on being told what its page does (`App::pump_behind`).
#[derive(Default)]
struct Parked {
    site: PageSite,
    notice: PageNotice,
    notice_shown: Option<(String, u64)>,
    load: Load,
    /// The count of finished loads of the page when the load began.
    load_began_at: u64,
    loaded_at: Option<Instant>,
    panel_closed_by_page: bool,
    held: Held,
    new_document: bool,
    question_from: Focus,
}

/// A drawn background, with the size and the choice it was drawn for.
type DrawnBackdrop = (
    ((u32, u32), Backdrop),
    crate::backdrop_view::BackdropPicture,
);

/// One window. What it shares with other windows of the same profile is reached through
/// `program`, and the fields that hold the same are handles to it.
struct App {
    program: Program,
    /// An ordinary window or a private one (`docs/design/ux/windows.md`, section 3).
    kind: WindowKind,
    /// The question before closing, while it is open, and which answer has the keyboard.
    close_question: Option<crate::close_question::Stop>,
    /// The window has asked to be closed, and has not yet been told that it was.
    closing: bool,
    options: Options,
    engine: Option<Engine>,
    /// Why there is no engine, if there is none.
    problem: Option<String>,
    /// The tabs of the window: one, for now. The page, its address and the message about the
    /// address belong to the tab.
    tabs: Tabs,
    /// The tiles of the new tab page. None are made by the browser.
    tiles: Vec<Tile>,
    /// The background of the new tab page as it was last drawn, with the size it was drawn
    /// for: drawn once for each size, and kept.
    backdrop: RefCell<Option<DrawnBackdrop>>,
    /// How many times the window's size has changed since a background was drawn, and whether
    /// the last change is still fresh.
    resizes: u64,
    resizing: bool,
    /// The tab whose new tab page has "Customise this page" open.
    customising: Option<TabId>,
    /// The panel of suggestions belongs to the search field of the new tab page.
    suggestions_below: bool,
    /// What of the profile the tiles were made from, and whether with sites visited often.
    tiles_seen: Option<(u64, bool)>,
    /// What is open under the tiles, and the tab it is open in.
    tile_edit: crate::sites::edit::Edit,
    tile_edit_tab: Option<TabId>,
    sites: Rc<RefCell<crate::sites::kept::Kept>>,
    /// What is chosen on the welcome page. Neither is, in advance.
    choices: Choices,
    /// Whether the self-check wants the panel over the page to be shown.
    demo_panel: bool,
    frame: Option<Handle>,
    /// How many pictures have been shown.
    frames: u64,
    /// How many times the window has been drawn, while the script runs.
    redraws: u64,
    scale: f32,
    /// The width of the window in logical pixels: what it was opened with, then what Iced
    /// reports when it changes.
    window_width: f32,
    window_height: f32,
    /// The size of the page area in logical pixels, once the window has reported it.
    page_size: Option<Size>,
    /// What the window tells screen readers.
    access: Access,
    /// The site button and its panel: what was blocked on the page, and the choices of the
    /// person (`site_state.rs`).
    site: SiteState,
    /// What the window says when a site does not work: the line under the toolbar, what was
    /// closed and agreed to, whether "Details" is open (`notice.rs`).
    notice: notice::State,
    /// The page of ours that was last shown, as its address and the number of loads then, so
    /// that the keyboard goes to its first button when a page appears (rule NK2).
    notice_shown: Option<(String, u64)>,
    /// The report's text as a field that can be read and selected and not written in (rule NR5):
    /// the same text as the report page's, put in again whenever the report changes.
    report_text: text_editor::Content,
    /// How the load of the page stands, for the moving line and the two things said of it (rules
    /// NG1 to NG3), where along its trip the line is, when the page loaded, and whether the system
    /// is set to show less motion.
    load: Load,
    load_began_at: u64,
    loaded_at: Option<Instant>,
    less_motion: bool,
    /// What hangs in the window, and what of it is still going (`surfaces.rs`).
    surfaces: Surfaces,
    /// Set if the blocker could not start, so that the button says that blocking does not work
    /// (rule SE6).
    blocker_failed: Option<Arc<AtomicBool>>,
    /// The panel was closed because the page changed under it (rule SP3), and the status says
    /// so until the next key or click.
    panel_closed_by_page: bool,
    /// The control that has the keyboard (`focus.rs`). It may name a control that has just gone;
    /// [`App::access_state`] gives the one that really has it.
    focus: Focus,
    /// Whether the keyboard was the last to move it (`focus::led_by_keyboard`).
    by_keyboard: bool,
    /// Whether the system is set to show where the keyboard is at all times (Windows).
    keyboard_cues: bool,
    /// What the system says about colours: light or dark (Iced reads it), and the contrast
    /// theme, if one is on (Windows).
    system: look::System,
    /// The colours the window is drawn in, from `system` and `--colours`.
    paint: Paint,
    script: Option<Script>,
    /// The run of `--check-smooth`, while it lasts.
    smooth: Option<Box<smooth::Run>>,
    screenshot_path: Option<PathBuf>,
    /// The timing of redraws of the window, which `--stats` runs after the self-check.
    bench: Option<Bench>,
    started: Instant,
    stats: Stats,
    stats_printed: bool,
    /// Keeps the self-check's test pages until the window closes.
    _pages: Option<TempDir>,
    /// The settings page, while a tab shows it, and the list of what it shows, made again after
    /// every key and click (`settings/describe.rs`): the window draws it and the accessibility
    /// tree is made from it.
    settings: Option<SettingsPage>,
    settings_items: Vec<SettingsItem>,
    /// The profile's settings, the file beside the program, and what they ask of the window.
    loaded: Rc<RefCell<Loaded>>,
    /// What `loaded.changes` was when the settings page last looked.
    settings_seen: u64,
    context: SettingsContext,
    /// The setting `appearance.text_size`, as a factor: the browser's own windows are drawn this
    /// much larger.
    text_scale: f32,
    /// The page of licences, written for the window to open when About's button is pressed. It
    /// is kept until the window closes (`licences.rs`).
    licences: Option<licences::Shown>,
    /// What sites may do: the question that is open, and what was answered (`permission/`).
    permissions: Permissions,
    /// What the engine asked of the window and has not been answered: the page waits for it.
    held: Held,
    /// The notifications that pages were allowed to show, the first of them in a card over the
    /// page (`notification.rs`).
    notifications: Notifications,
    /// Whether a new document began since the permissions looked at the page.
    new_document: bool,
    /// Where the keyboard was before it went into the question, so that it can be put back
    /// (rule PK7).
    question_from: Focus,
    /// Which question is shown: the tab, the form and the host. When it changes, the question is
    /// put at its beginning.
    question_shown: Option<(TabId, Form, String)>,
    /// The keys that the page was given the press of, so that it is given the release (`keys.rs`).
    page_keys: PageKeys,
    /// Whether the engine was last told that the page has the keyboard.
    page_told: bool,
    /// Scrolling with the middle button (`app/autoscroll.rs`).
    middle: autoscroll::MiddleScroll,
    /// The bookmarks, and the page that shows them (`bookmarks/`). Held from the start whether
    /// or not a tab shows the page: the star, the commands and the suggestions ask it.
    bookmarks: BookmarkPage,
    /// The list of what the bookmarks page shows, made again after every key and click, while a
    /// tab shows it: the window draws it and the accessibility tree is made from it.
    bookmarks_items: Vec<BookmarkItem>,
    /// The profile folder's file of bookmarks, if there is a profile folder.
    bookmarks_store: Option<BookmarkStore>,
    /// The history, and the page that shows it (`history/`). Held from the start whether or not
    /// a tab shows the page: a finished load, the command and the suggestions ask it.
    history: HistoryPage,
    /// The list of what the history page shows, made again after every key and click, while a
    /// tab shows it.
    history_items: Vec<HistoryItem>,
    /// The profile folder's file of the history, if there is a profile folder.
    history_store: Option<HistoryStore>,
    /// The panel under the address field while it is open: what Enter will do, and the rows.
    suggestions: Option<Suggestions>,
    /// Whether a press that began in that panel still lasts.
    suggestions_held: bool,
    /// What a screen reader is told of that panel, once typing pauses (rule A5).
    announced: address_suggest::Announced,
    /// How many times the text of the field has been typed in, to know when it paused.
    typed_count: u64,
    /// What the tabs that are not shown keep, by their numbers.
    parked: HashMap<TabId, Parked>,
    /// Where the pointer was last seen on the row of tabs, from its left edge (for a press, a
    /// middle click and a drag).
    tabs_pointer: Option<f32>,
    /// The label of a group that the left button was pressed on and not yet let go.
    label_pressed: Option<GroupId>,
    /// What the status says of the groups of tabs, until the next key or press.
    tabs_said: Option<String>,
    /// The window's own title bar, while it has one.
    chrome: Option<Chrome>,
    /// The left button on the row: whether it is down, and whether that is a drag.
    hand: Hand,
    /// What it holds, and what that is held on (`app/tab_drag.rs`).
    drag: tab_drag::Drag,
    /// How far the row of tabs is scrolled.
    tab_scroll: f32,
    /// The tabs of last time and which of them the window started with (rules TB11 and GR11),
    /// until the engine has started and the others are opened.
    restore: Option<(SavedTabs, usize)>,
    /// The tabs that were last written for the next start (rule TB11).
    remembered: SavedTabs,
    /// Once the engine draws no more: the tabs that were kept for the next start, and whether
    /// the window may say that they come back (issue #1032).
    after_restart: Option<(SavedTabs, bool)>,
    /// The id that this window's tabs are known by among those of the program's windows
    /// (`app/open_tabs.rs`).
    row: u64,
    /// The tabs of the other windows of last time, which the start still has to open, and whether
    /// their pages wait until they are gone to (`app/windows.rs`).
    more_windows: Vec<(SavedTabs, bool)>,
    /// The find bar (`app/find.rs`).
    find: find::FindState,
    /// The zoom of pages (`app/zoom.rs`).
    zoom: zoom::ZoomState,
    /// What was blocked in the last 7 days, for the new tab page (`blocked_days.rs`).
    blocked_days: Rc<RefCell<BlockedDays>>,
    /// The files that were taken, and the list of them (`download_manager.rs`).
    downloads: Rc<RefCell<Downloads>>,
    /// Whether the panel of the downloads button is open (rule DL6).
    downloads_open: bool,
    /// The row of downloads whose menu is open.
    downloads_menu: Option<u64>,
    /// What the search field of the page of downloads holds.
    downloads_search: String,
    /// Whether the menu is open, and the line about an update (`app/menu.rs`).
    menu: menu::MenuState,
    /// The drop-down list of the page's `<select>`, while it is open (`app/select.rs`), and the
    /// key press that it took last, which the page is not given.
    select: Option<select::Open>,
    select_took: Option<Shortcut>,
    /// The keys whose press has done its work and moved the keyboard: a Cancel that gave it to
    /// the page, or Enter in the address field. Until the key is let go, that press goes to
    /// nobody else.
    key_used: Option<String>,
    /// The request for a file, or on Windows for a colour, whose system window is open.
    file_dialog: Option<u64>,
    /// Whether Shift is held down, wherever the keyboard is.
    shift_held: bool,
    /// The address that the window which `wants_window` asks for is to load.
    wants_address: Option<Url>,
    /// The box of the shown page's `alert`, `confirm` or `prompt` (`app/page_message.rs`).
    page_message: Option<crate::page_message::Shown>,
    /// The menu of a tab, while it is open (`app/tab_menu.rs`).
    tab_menu: Option<tab_menu::Open>,
    /// What the last download to end said, for the line at the foot of the page, until the next
    /// key or click.
    downloads_said: Option<String>,
    /// Which window this is, for what it shares with the others (`Program::open_window`).
    number: u64,
    /// Why this window keeps nothing, when it was not asked to (rules DF6 to DF8): said in the
    /// panel over the page until the next key.
    kept_said: Option<String>,
    /// That the processor draws the pages now, since a lost graphics card (issue #1416): said
    /// in the panel over the page until the next key.
    card_said: Option<&'static str>,
    /// Whether the window has the keyboard. A tab of a window without it is behind, for what a
    /// page asks (rules WN4 and PG4).
    focused: bool,
    /// Whether the system has said of this window that it has the keyboard, or has not.
    focus_heard: bool,
    /// Set once the window is open and has been shown: the page test waits for it. A window on
    /// a start page has no `page_size`, which only the view of a web page reports.
    shown: bool,
    /// Set for the window that the program starts with: it asks for the keyboard when it is
    /// shown (issue #2256). Windows gives a program that a script started none by itself.
    takes_keyboard: bool,
    /// Set by the command "New window" until the window has been opened (`app/windows.rs`).
    wants_window: Option<WindowKind>,
    /// A site whose data this window cleared: the other windows of its kind load its pages
    /// again.
    cleared_site: Option<String>,
    /// What the tab's menu or a drag asked for, until `app/windows.rs` has done it.
    tab_move: Option<moved::Request>,
    /// The windows that a tab of this one may move to: the number of each and the name of its
    /// shown tab, for the tab's menu.
    other_windows: Vec<(u64, String)>,
    /// The settings that this window last did what they say with (`app/settings_page.rs`).
    applied: crate::settings::profile::Profile,
}

/// Starts the content blocker if a lists file was given (issue #248). It reads the file in a
/// thread of its own, and every request of the first page waits until it can answer (BQ1), so
/// the engine can be started at once. Also makes what the site button knows ([`SiteState`]): the
/// hook is told not to ask the blocker about a page of a site where blocking is off (rule SE4),
/// and the flag is set if the blocker could not start, so that the button says so (rule SE6).
fn start_blocker(options: &Options) -> (Option<Hook>, SiteState, Option<Arc<AtomicBool>>) {
    let profile = options.profile.as_ref().map(Profile::new);
    let Some(path) = options.lists.as_ref() else {
        // Without a lists file nothing is blocked, and the button says that blocking is off for
        // all sites (rule SE5).
        return (None, SiteState::new(SwitchBlocker::Off, profile), None);
    };
    let site = SiteState::new(SwitchBlocker::On, profile);
    // A file that cannot be read is named by nothing, and the start says why it failed.
    let source = Source::from_file(path).unwrap_or_else(|_| Source {
        path: path.clone(),
        named: Named::of(b"", ""),
    });
    let blocker = Blocker::start(vec![source], None);
    let failed = Arc::new(AtomicBool::new(false));
    let (waiter, flag) = (blocker.clone(), failed.clone());
    std::thread::spawn(move || {
        if let State::NotWorking(why) = waiter.wait_for_start() {
            note!("preck-shell: the content blocker is not working, nothing is blocked: {why}");
            flag.store(true, Ordering::SeqCst);
            wake();
        }
    });
    let shared = site.shared();
    let hook = Hook::new(blocker).with_exception(Arc::new(move |page| shared.is_off_for(page)));
    (Some(hook), site, Some(failed))
}

/// Has the window look when a second start has handed something over (rule DF5): a thread looks
/// in the folder's inbox a few times a second, and wakes the window only when something is there.
fn watch_for_second_starts(folder: PathBuf) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            if crate::data_folder::has_requests(&folder) {
                wake();
            }
        }
    });
}

/// Whether the window draws its own title bar on this system.
const OWN_TITLE_BAR: bool = cfg!(any(windows, target_os = "linux"));

/// Opens the window and runs until the last window is closed.
pub fn run(options: Options) -> iced::Result {
    windows::run(options)
}

impl App {
    fn title(&self) -> String {
        // The system, its task list and its logs keep titles: a private window's names no
        // page (rule PM4 of `docs/design/ux/windows.md`).
        if self.kind.is_private() {
            return strings::private::WINDOW.to_owned();
        }
        let tab = self.tabs.active();
        match tab.content {
            Content::Start(page) => strings::window_title(Some(&page.tab_label(strings::NO_TITLE))),
            Content::Settings => strings::window_title(Some(strings::settings::TITLE)),
            Content::Bookmarks => strings::window_title(Some(strings::bookmarks::TITLE)),
            Content::History => strings::window_title(Some(strings::history::TITLE)),
            // The heading of the report page is the tab's title (NA5).
            Content::Report | Content::Downloads => {
                strings::window_title(Some(&tab.label(strings::NO_TITLE)))
            },
            // A page of ours gives the tab its heading as its title (NA5), if it has one to give.
            Content::Web => match self.ours().as_ref().and_then(notice::Screen::title) {
                Some(title) => strings::window_title(Some(title)),
                None => strings::window_title(tab.web_name().as_deref()),
            },
        }
    }

    /// Hides the page while the window is minimised, and shows it when it comes back.
    fn set_minimised(&self, minimised: bool) -> Task<Message> {
        if let Some(engine) = &self.engine {
            engine.set_minimised(minimised);
        }
        Task::none()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        follow_pointer(&mut self.tabs_pointer, &message);
        let followed = self.follow_profile();
        let task = self.handle(message);
        Task::batch([followed, self.settle(task)])
    }

    /// What another window did: the settings, bookmarks, history and zoom that the windows share
    /// are seen in this one too (rule WN2).
    fn follow_other_window(&mut self) -> Task<Message> {
        let followed = self.follow_profile();
        Task::batch([followed, self.settle(Task::none())])
    }

    /// What follows every message, whatever it was.
    fn settle(&mut self, task: Task<Message>) -> Task<Message> {
        self.tell_frame();
        // The engine is told when the page gains or loses the keyboard, so that a field of the
        // page shows its caret only while the person can type into it.
        self.tell_page_about_the_keyboard();
        // The tabs that are open are written for the next start, if they changed (rule TB11).
        self.remember_tabs();
        // The connection of a page of ours is the one of a page that could not be loaded.
        self.site.set_failed(self.ours().is_some());
        // A question about a site's data does not outlast its page: a load that failed or a
        // crash leaves the panel on its first view (issue #2914).
        if crate::site::site_key(&self.page_address()).is_none() {
            self.site.drop_question();
        }
        self.refresh_bookmarks();
        self.refresh_history();
        self.refresh_tiles();
        // What the page answered to the find bar, and the zoom that each page has (`app/find.rs`,
        // `app/zoom.rs`).
        self.find_follow();
        self.zoom_follow();
        self.autoscroll_follow();
        // Another question than the one before is read from its beginning.
        let task = match self.question_moved() {
            Some(top) => Task::batch([top, task]),
            None => task,
        };
        // The drop-down list that the shown page waits for (`app/select.rs`).
        let task = Task::batch([task, self.follow_select()]);
        let task = Task::batch([task, self.follow_files()]);
        let task = Task::batch([task, self.follow_colour()]);
        let task = Task::batch([task, self.follow_page_message()]);
        // A control that had the keyboard may have gone (a button that was disabled).
        let task = match self.settle_focus() {
            Some(moved) => Task::batch([task, moved]),
            None => task,
        };
        // The menu is closed when the person leaves the tab (rule MN11).
        if self.menu.on.is_some() && !self.menu_is_open() {
            self.menu.on = None;
        }
        // So is the menu of a tab, also when its tab is gone.
        if self.tab_menu.is_some() &&
            self.tab_menu_data().is_none() &&
            self.group_menu_data().is_none()
        {
            self.tab_menu = None;
        }
        // What was opened comes, and what was closed goes (`app/motion.rs`).
        self.follow_surfaces();
        // Whatever the message did, the window may now show something else. If it does, its
        // parts are looked for again, and the tree is made again from what is found.
        match self.survey_if_changed() {
            Some(survey) => Task::batch([task, survey]),
            None => task,
        }
    }

    /// If another question is shown than after the last message (the next one that waited, one of
    /// another tab or of a new page), what puts it at its beginning.
    fn question_moved(&mut self) -> Option<Task<Message>> {
        let shown = self
            .permissions
            .question()
            .map(|question| (self.tabs.active().id, question.form, question.host));
        if shown == self.question_shown {
            return None;
        }
        self.question_shown = shown;
        self.question_shown
            .is_some()
            .then(|| widget::operate(question_view::to_the_top()))
    }

    /// Keeps the smallest window as large as the text size needs it, and makes a window that is
    /// narrower than that wider.
    fn fit_window(&self) -> Task<Message> {
        let scale = self.text_scale;
        let (width, height) = crate::toolbar::min_window(scale);
        // Iced takes these in the window's own logical pixels.
        let least = Size::new(width / scale, height / scale);
        let wider = (self.window_width < least.width - 0.5)
            .then(|| Size::new(least.width, self.window_height));
        self.window_task(move |id| {
            let grown = wider.map_or_else(Task::none, |size| window::resize(id, size));
            Task::batch([window::set_min_size(id, Some(least)), grown])
        })
    }

    /// Does what a message asks, and notes whether the keyboard or the pointer is leading, which
    /// says whether the ring is drawn (issue #730).
    fn handle(&mut self, message: Message) -> Task<Message> {
        if self.used_press_takes(&message) {
            return Task::none();
        }
        if let Some(task) = self.close_question_takes(&message) {
            return task;
        }
        if self.autoscroll_takes_key(&message) {
            return Task::none();
        }
        let travels = match &message {
            Message::Key(shortcut) => {
                Some(!shortcut.ctrl && !shortcut.alt && matches!(shortcut.key, Key::Tab | Key::F6))
            },
            Message::Chord(_) | Message::SettingsInput(_) => Some(false),
            Message::PointerDown => {
                self.note(Cause::Pointer);
                None
            },
            Message::Platform(FromPlatform::Action(request))
                if request.action == AccessAction::Focus =>
            {
                self.note(Cause::AssistiveTool);
                None
            },
            _ => None,
        };
        let Some(travels) = travels else {
            return self.act(message);
        };
        let before = self.keyboard_place();
        let task = self.act(message);
        let moved = before != self.keyboard_place();
        self.note(Cause::Key { travels, moved });
        task
    }

    /// The control that has the keyboard and, on the pages with stops of their own, which.
    fn keyboard_place(&self) -> impl PartialEq + use<> {
        (
            self.focus,
            self.settings.as_ref().map(SettingsPage::keyboard_place),
            self.bookmarks.focus.clone(),
            self.history.focus.clone(),
        )
    }

    /// A key that does something ends what the status line said before it.
    fn forget_what_was_said(&mut self) {
        self.panel_closed_by_page = false;
        self.downloads_said = None;
        self.kept_said = None;
        self.card_said = None;
        self.tabs_said = None;
    }

    fn note(&mut self, cause: Cause) {
        self.by_keyboard = focus::led_by_keyboard(self.by_keyboard, cause);
        self.show_rings();
    }

    fn show_rings(&mut self) {
        self.paint = self
            .paint
            .with_rings(self.by_keyboard || self.keyboard_cues);
    }

    fn act(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Gone(serial) => {
                self.surfaces.done(serial);
                Task::none()
            },
            Message::Came(kind) => {
                self.surfaces.came(kind);
                Task::none()
            },
            Message::Wake => {
                // Cleared first: a wake-up that arrives while the engine works starts another round.
                WAKE_PENDING.store(false, Ordering::SeqCst);
                let second = self.take_second_starts();
                let pumped = self.pump();
                let tabs = self.pump_page_tabs();
                Task::batch([second, pumped, tabs, self.pump_middle()])
            },
            Message::LoadStep => {
                if matches!(self.load, Load::Loaded | Load::Stopped) &&
                    self.loaded_at.is_some_and(|at| at.elapsed() > LOADED_SHOWN)
                {
                    self.load = Load::Idle;
                    self.loaded_at = None;
                }
                Task::none()
            },
            Message::Smooth(event) => self.smooth_event(event),
            Message::Tick => {
                self.redraws += 1;
                let pumped = self.pump();
                let tabs = self.pump_page_tabs();
                Task::batch([pumped, tabs, self.pump_middle()])
            },
            Message::AddressEdited(typed) => self.type_address(typed),
            Message::TypingPaused(count) => {
                self.typing_paused(count);
                Task::none()
            },
            Message::Command(command) => self.run(command),
            Message::AddressSubmitted => {
                // The field says so before the window hears of the press itself.
                self.key_used = Some("Enter".to_owned());
                self.forget_what_was_said();
                self.run(Command::GoToAddress)
            },
            Message::StarPressed => {
                self.site.close_panel();
                self.leave_menu();
                let moved = self.set_focus(Focus::Star);
                Task::batch([moved, self.bookmark_this_page()])
            },
            Message::BookmarksAct(stop) => self.bookmarks_act(stop),
            Message::HistoryAct(stop) => self.history_act(stop),
            Message::BookmarksMenuClose => self.close_bookmarks_menu(),
            Message::HistoryMenuClose => self.close_history_menu(),
            Message::SuggestionPressed(index) => self.open_suggestion(index),
            Message::SuggestionsHeld => {
                self.suggestions_held = true;
                Task::none()
            },
            Message::SuggestionsLet => {
                self.let_go_of_panel();
                Task::none()
            },
            Message::SettingsAct(act) => self.settings_act(act),
            Message::SidePressed(entry) => self.press_side(entry),
            Message::SettingsInput(input) => self.settings_input(input),
            Message::Chord(chord) => self.chord(chord),
            Message::TabsMoved(point) => self.tabs_moved(point),
            Message::TabsPressed => self.tabs_pressed(),
            Message::TabsReleased => self.tabs_released(),
            Message::TabsMiddle => self.tabs_middle(),
            Message::PictureWaitOver => {
                self.picture_wait_over();
                Task::none()
            },
            Message::TabHeld(hold) => {
                self.tab_held(hold);
                Task::none()
            },
            // The pointer is no longer followed: `follow_pointer` has done that.
            Message::TabsLeft => {
                self.label_pressed = None;
                self.let_go_of_onto();
                Task::none()
            },
            Message::Chrome(message) => self.chrome_message(message),
            Message::PointerReleased => self.let_go_outside(),
            Message::PointerAt(at) => self.pointer_at(at),
            Message::DragScroll(now) => self.drag_scroll(now),
            Message::TabsScrolled(offset) => {
                self.tab_scroll = offset;
                // The wheel during a drag moves the row under what is held.
                self.drag_on()
            },
            Message::CloseTab(index) => self.close_tab(index),
            Message::FindEdited(text) => self.find_edited(text),
            Message::FindFocused(focused) => {
                self.find_focused(focused);
                Task::none()
            },
            Message::ModifiersHeld { ctrl, shift } => {
                self.zoom.hold_ctrl(ctrl);
                self.shift_held = shift;
                Task::none()
            },
            Message::Pressed(command) => {
                // A click puts the keyboard on the button, and presses it. A click on another
                // control closes the panel without taking the keyboard back to its own button
                // (rule SK3).
                self.site.close_panel();
                self.leave_menu();
                let moved = self.set_focus(Focus::Button(command));
                Task::batch([moved, self.press_button(command)])
            },
            Message::SiteButton => self.toggle_site_panel(),
            Message::DownloadsButton => self.toggle_downloads(),
            Message::DownloadsPanelPressed(index) => self.downloads_panel_press(index),
            Message::DownloadsPagePressed(index) => self.downloads_page_press(index),
            Message::DownloadsMenuClose => self.close_downloads_menu(),
            Message::CloseDownloads => self.close_downloads_panel(),
            Message::MenuButton => self.toggle_menu(false),
            Message::MenuPressed(stop) => self.menu_press(stop),
            // A click outside the menu closes it. On a control, the control says where the
            // keyboard goes; elsewhere it is back on the menu button.
            Message::CloseMenu => {
                self.leave_menu();
                Task::none()
            },
            Message::InMenu => Task::none(),
            Message::TabsContext => self.tabs_context(),
            Message::SelectPressed(option) => self.select_press(option),
            Message::SelectScrolled(offset) => self.select_scrolled(offset),
            Message::LeaveSelect => self.leave_select(),
            Message::FilesChosen(number, chosen) => self.files_chosen(number, chosen),
            Message::ColourChosen(number, chosen) => self.colour_chosen(number, chosen),
            Message::PageMessageSwatch(at) => self.message_swatch(at),
            Message::PageMessageAnswer(accept) => self.answer_shown_message(accept),
            Message::PageMessageTyped(value) => self.message_typed(&value),
            Message::PageMessageTicked => self.message_ticked(),
            Message::PageMessageBeside => self.message_pressed_beside(),
            Message::PageMessageFocused(focused) => {
                self.message_focused(focused);
                Task::none()
            },
            Message::TabMenuPressed(stop) => self.tab_menu_press(stop),
            Message::CloseTabMenu => self.close_tab_menu(),
            Message::GroupMenuPressed(stop) => self.group_menu_press(stop),
            Message::GroupNamed(name) => self.group_named(&name),
            Message::GroupNameFocused(focused) => {
                self.group_name_focused(focused);
                Task::none()
            },
            Message::QuestionAnswer(answer) => self.answer_question(answer),
            Message::QuestionSeen(showing) => {
                self.permissions.seen(showing);
                Task::none()
            },
            Message::QuestionScrolled | Message::PageMessageScrolled if self.access.attached => {
                self.survey()
            },
            Message::QuestionScrolled | Message::PageMessageScrolled => Task::none(),
            Message::QuestionLabel => self.set_focus(Focus::Question(QuestionStop::Sentence)),
            Message::BlockedLabel => self.blocked_press(),
            Message::NotificationClose => {
                self.site.close_panel();
                self.close_notification()
            },
            Message::PanelPressed(control) => self.panel_press(control),
            Message::ClosePanel => {
                // A click outside the panel closes it and does nothing else (section 9.3).
                self.site.close_panel();
                self.set_focus(Focus::Site)
            },
            Message::Keyboard(event) => Task::batch(
                events::key_messages(event)
                    .map(|message| self.update(message))
                    .collect::<Vec<_>>(),
            ),
            Message::Key(shortcut) => {
                self.forget_what_was_said();
                self.key(shortcut)
            },
            Message::CloseRequested => self.request_close(),
            Message::CloseQuestion(answer) => self.answer_close_question(answer),
            Message::PageKey(event) => {
                self.page_key(&event);
                Task::none()
            },
            Message::PageIme(event) => {
                self.page_ime(&event);
                Task::none()
            },
            Message::OutsideQuestion => self.press_outside_question(),
            // Noted by `handle`.
            Message::PointerDown => Task::none(),
            Message::MousePressed => {
                self.panel_closed_by_page = false;
                // What was said of the groups is over with the next press, wherever it is. A
                // group folds when its label is let go, which is after this.
                self.tabs_said = None;
                // A click takes the keyboard from a stop of the window's own page, as it does
                // from a button.
                if matches!(self.focus, Focus::Stop(_)) &&
                    self.ours().is_none() &&
                    self.tabs.active().content != Content::Report
                {
                    self.focus = Focus::Page;
                }
                let address = operation::is_focused(ADDRESS_ID).map(Message::AddressFocused);
                // The find bar's field is Iced's own as well: a click on it gives it the keyboard.
                let address = Task::batch([address, self.find_probe(), self.group_name_probe()]);
                let address = Task::batch([address, self.message_probe()]);
                // The search field of the new tab page is Iced's own too.
                let address = if self.shows_new_tab() && self.new_tab_shows().search {
                    Task::batch([
                        address,
                        operation::is_focused(new_tab_view::search_id())
                            .map(Message::SearchFocused),
                    ])
                } else {
                    address
                };
                // The description is Iced's own field too: a click on it gives it the keyboard.
                if self.tabs.active().content == Content::Report {
                    Task::batch([
                        address,
                        operation::is_focused(report_view::describe_id())
                            .map(Message::DescribeFocused),
                    ])
                } else if self.password_stop().is_some() {
                    Task::batch([
                        address,
                        operation::is_focused(notice_view::password_id())
                            .map(Message::ProxyPasswordFocused),
                    ])
                } else {
                    address
                }
            },
            Message::AddressFocused(focused) => {
                // Iced's field takes the keyboard from a click on itself, and gives it up on a
                // click anywhere else. The window's own idea of it follows. A click on a button
                // or on the page says so itself, and comes to the same.
                if focused {
                    // The field took the keyboard from a click on itself: the panel is closed,
                    // and the keyboard is not taken back to the site button (rule SK3).
                    self.site.close_panel();
                    // At rest the field shows a shorter text than the one it holds, so a press
                    // that gives it the keyboard selects the whole address, which can then be
                    // read and copied (section 3.1 of the address field).
                    let came = self.focus != Focus::Address;
                    self.focus = Focus::Address;
                    if came {
                        return operation::select_all(ADDRESS_ID);
                    }
                } else if self.focus == Focus::Address {
                    self.focus = Focus::Page;
                    // A press that began in the panel keeps it until it is over.
                    if !self.suggestions_held {
                        self.close_panel_of_field();
                    }
                }
                Task::none()
            },
            Message::Choose(choice) => {
                self.choices.toggle(choice);
                Task::none()
            },
            Message::Proceed => self.proceed(),
            Message::Tiles(said) => self.tiles_said(said),
            Message::ReopenClosed(number) => self.reopen_page(number),
            Message::NewTab(said) => self.new_tab_said(said),
            Message::SearchFocused(focused) => {
                self.search_focused(focused);
                Task::none()
            },
            Message::SizeRested(count) => {
                self.size_rested(count);
                Task::none()
            },
            Message::NoticePressed(index) => {
                // A click on a button of a page of ours puts the keyboard on it and presses it.
                self.site.close_panel();
                let moved = self.set_focus(Focus::Stop(index));
                Task::batch([moved, self.notice_press(index)])
            },
            Message::LinePressed(index) => {
                self.site.close_panel();
                let moved = self.set_focus(Focus::Line(index));
                Task::batch([moved, self.line_press(index)])
            },
            Message::ReportChoose(problem) => {
                if let Some(report) = self.tabs.active_mut().report.as_mut() {
                    report.choose(problem);
                }
                self.refresh_report_text();
                self.set_focus(Focus::Stop(0))
            },
            Message::ReportTick(tick) => {
                if let Some(report) = self.tabs.active_mut().report.as_mut() {
                    report.toggle(tick);
                }
                self.refresh_report_text();
                match self.report_stop_index(ReportStop::Tick(tick)) {
                    Some(index) => self.set_focus(Focus::Stop(index)),
                    None => Task::none(),
                }
            },
            Message::ReportDescribe(written) => {
                if let Some(report) = self.tabs.active_mut().report.as_mut() {
                    report.describe(&written);
                }
                self.refresh_report_text();
                // Whatever is typed in the field, the field has the keyboard.
                if let Some(index) = self.report_stop_index(ReportStop::Describe) {
                    self.focus = Focus::Stop(index);
                }
                Task::none()
            },
            Message::ReportEdit(action) => {
                // The report can be read and selected, and not written in (NR5): a change is
                // dropped, and the text is what the page says it is.
                if !action.is_edit() {
                    if matches!(action, text_editor::Action::Click(_)) &&
                        let Some(index) = self.report_stop_index(ReportStop::Text)
                    {
                        self.focus = Focus::Stop(index);
                    }
                    self.report_text.perform(action);
                }
                Task::none()
            },
            Message::ReportPressed(index) => {
                self.site.close_panel();
                let moved = self.set_focus(Focus::Stop(index));
                Task::batch([moved, self.report_press(index)])
            },
            Message::ProxyPassword(typed) => {
                self.notice.type_password(typed);
                if let Some(index) = self.password_stop() {
                    self.focus = Focus::Stop(index);
                }
                Task::none()
            },
            Message::ProxyPasswordFocused(focused) => {
                if let Some(index) = self.password_stop() {
                    if focused {
                        self.focus = Focus::Stop(index);
                    } else if self.focus == Focus::Stop(index) {
                        self.focus = Focus::Page;
                    }
                }
                Task::none()
            },
            Message::DescribeFocused(focused) => {
                let describe = self.report_stop_index(ReportStop::Describe);
                if focused {
                    if let Some(index) = describe {
                        self.focus = Focus::Stop(index);
                    }
                } else if let Some(index) = describe &&
                    self.focus == Focus::Stop(index)
                {
                    self.focus = Focus::Page;
                }
                Task::none()
            },
            Message::Page(event) => {
                let resized = matches!(event, PageEvent::Resized(_));
                // The list stands where its `<select>` was at the size before.
                let left = if resized {
                    self.leave_select()
                } else {
                    Task::none()
                };
                let task = Task::batch([left, self.page_event(event)]);
                // The page area changing size means the whole window has: look at it again.
                if resized && self.access.attached {
                    Task::batch([task, self.survey()])
                } else {
                    task
                }
            },
            Message::Scale(scale) => {
                if scale > 0.0 {
                    self.scale = scale;
                    self.apply_size();
                    self.publish_tree(false);
                }
                let left = self.leave_select();
                Task::batch([left, self.fit_window()])
            },
            // Windows reports a minimised window as one of no size (issue #990). The size from
            // before stays, for the window and for the page.
            Message::Width(width, height) if width <= 0.0 || height <= 0.0 => {
                self.set_minimised(true)
            },
            Message::Minimised(minimised) => self.set_minimised(minimised),
            Message::WindowFocused => {
                self.focused = true;
                self.focus_heard = true;
                // A page that comes back from minimised is visible before it has the focus.
                let shown = self.set_minimised(false);
                if let Some(engine) = &self.engine {
                    engine.set_window_focused(true);
                }
                // A question of this window appears again: its half second starts now (PQ10).
                self.permissions.set_front(self.shows_a_site());
                shown
            },
            // Linux says nothing of the size: the window is asked when it loses the keyboard.
            // X11 reports the loss again when a window is mapped, so one that comes back
            // without the keyboard is asked too, and both answers count. Wayland does not
            // tell a window, and the answer there is nothing.
            Message::WindowUnfocused => {
                self.focused = false;
                self.focus_heard = true;
                // The release of a key that is held now may never come: the next press is a
                // new one.
                self.key_used = None;
                self.select_took = None;
                if let Some(engine) = &self.engine {
                    engine.set_window_focused(false);
                }
                self.permissions.set_front(false);
                self.end_autoscroll();
                self.window_task(|id| {
                    window::is_minimized(id).then(|minimised| match minimised {
                        Some(minimised) => Task::done(Message::Minimised(minimised)),
                        None => Task::none(),
                    })
                })
            },
            Message::Width(width, height) => {
                let _ = self.set_minimised(false);
                // The menu is never wider than the window, and Iced draws it again.
                let background = if (width, height) == (self.window_width, self.window_height) {
                    Task::none()
                } else {
                    self.background_resized()
                };
                self.window_width = width;
                self.window_height = height;
                // The keyboard's place in a question stays in view.
                let shown = self.reveal_question();
                // The buttons of the title bar stand at the right edge: their places in the
                // tree are looked for again.
                if self.chrome.is_some() && self.access.attached {
                    Task::batch([shown, background, self.ask_maximised(), self.survey()])
                } else {
                    Task::batch([shown, background, self.ask_maximised()])
                }
            },
            Message::Screenshot(screenshot) => {
                if let Some(bench) = self.bench.take() {
                    return self.bench_round(bench, Some(&screenshot));
                }
                let result = match self.screenshot_path.take() {
                    Some(path) => save_screenshot(&path, &screenshot),
                    None => Err("a screenshot arrived that nobody asked for".to_string()),
                };
                let Some(script) = self.script.as_mut() else {
                    return Task::none();
                };
                let action = script.screenshot_taken(result);
                match action {
                    Some(action) => self.perform(action),
                    None => Task::none(),
                }
            },
            Message::Opened(id) => {
                self.access.window = Some(id);
                // A window that the system opens without the keyboard is never told that it
                // has lost it: until the system says that it has it, it has not.
                if !self.focus_heard {
                    self.focused = false;
                    if let Some(engine) = &self.engine {
                        engine.set_window_focused(false);
                    }
                    self.permissions.set_front(false);
                }
                let fit = self.fit_window();
                limit::step("attaching the accessibility adapter");
                let own_title_bar = self.chrome.is_some();
                let clock = self.engine.as_ref().map(Engine::clock);
                window::run(id, move |window| {
                    // The pictures are timed by the screen that this window is on.
                    if let (Some(clock), Some(screen)) = (&clock, screen::of(window)) {
                        clock.set_screen(screen.clone());
                        crate::pace::hold_to(screen::handle(window), screen);
                    }
                    // AccessKit's adapter first: it must be attached before the window is shown.
                    let attached = bridge::install(id, window);
                    if own_title_bar && let Err(error) = frame::install(id, window) {
                        note!("preck-shell: the title bar: {error}");
                    }
                    // After the title bar, so that it sees each message first.
                    if let Err(error) = pointer_place::attach(window) {
                        note!("preck-shell: the pointer's place: {error}");
                    }
                    attached
                })
                .map(Message::AccessAttached)
                .chain(fit)
            },
            Message::FileChosen(place) => self.file_chosen(place),
            Message::AccessAttached(result) => {
                let attached = match result {
                    Ok(attached) => attached,
                    Err(error) => {
                        note!("preck-shell: no screen reader can read the window: {error}");
                        false
                    },
                };
                self.access.attached = attached;
                if attached {
                    note!("preck-shell: AccessKit's adapter is attached to the window");
                }
                // The window was opened hidden for the adapter's sake. Show it now.
                limit::step("showing the window");
                self.shown = true;
                let show = match self.access.window {
                    Some(id) if bridge::HIDE_UNTIL_INSTALLED => {
                        let visible = window::set_mode(id, window::Mode::Windowed);
                        // Does nothing where the window has the keyboard already, as after a
                        // double click. Only Windows hides the window until here.
                        if self.takes_keyboard {
                            visible.chain(window::gain_focus(id))
                        } else {
                            visible
                        }
                    },
                    _ => Task::none(),
                };
                if !attached {
                    return show;
                }
                // The tree is there before anything asks for it, with no places in it yet.
                self.publish_tree(true);
                Task::batch([show, self.survey()])
            },
            Message::Surveyed(surveyed) => {
                self.access.answered_look = self.access.answered_look.max(surveyed.look);
                self.access.parts = surveyed.parts;
                self.access.answered = surveyed.of;
                self.access.caret = surveyed.caret;
                self.publish_tree(false);
                if self.access.answered.as_deref() == Some(&self.surveyable_state()) {
                    return self.look_again_if_items_are_missing();
                }
                // The answer is for what the window showed before. If the last look has
                // already answered, nothing better is on its way, and forgetting what was
                // looked at makes `survey_if_changed` look again. While a look is still out,
                // its answer is waited for, so a page that changes all the time does not add
                // looks of its own.
                if self.access.answered_look == self.access.looks {
                    self.access.surveyed = None;
                }
                Task::none()
            },
            Message::Input => {
                if self.watched() {
                    self.survey()
                } else {
                    Task::none()
                }
            },
            Message::Platform(FromPlatform::Activated) => {
                note!("preck-shell: an assistive tool asked for the window's tree");
                // Only now does the engine build the tree of the page (issue #119), and the
                // window's tree is made again with the node that it hangs from, before
                // anything of the page is handed over.
                self.start_page_tree();
                self.publish_tree(true);
                self.forward_page_updates();
                self.survey()
            },
            Message::Platform(FromPlatform::Action(request)) => self.access_action(request),
            Message::SystemMode(mode) => {
                self.system.dark = mode == theme::Mode::Dark;
                self.restyle();
                Task::none()
            },
            Message::SystemContrast(contrast, cues, less_motion, scroll_bars) => {
                self.system.contrast = contrast;
                self.keyboard_cues = cues;
                self.less_motion = less_motion;
                if let Some(engine) = &self.engine {
                    engine.set_system_less_motion(less_motion);
                    engine.set_system_scroll_bars(contrast, scroll_bars);
                }
                self.restyle();
                let facts = self.settings_facts();
                if let Some(page) = self.settings.as_mut() {
                    page.facts = facts;
                }
                self.refresh_settings();
                Task::none()
            },
        }
    }
}

impl App {
    /// Whether the setting `site_data.clear_on_close` is in force as "on": "Privacy first"
    /// turns it on.
    fn deletes_site_data_on_close(&self) -> bool {
        self.loaded
            .borrow()
            .profile
            .in_force(&self.context, "site_data.clear_on_close") ==
            "on"
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // The window can be closed while a proxy server is being typed: it is written, and
        // nothing else is done with it here.
        let _ = self.follow_profile();
        if let Some(page) = self.settings.as_mut() &&
            page.draft.is_some()
        {
            page.take_draft();
            self.loaded.borrow_mut().keep(&page.profile);
        }
        // Nothing of a private session is left once its last window is gone (rule PV4).
        if self.program.is_last_private(self.kind) {
            self.forget_private_session();
        }
        // The downloads are the program's: they go on while another window is open.
        self.downloads.borrow_mut().window_gone(self.number);
        if self.program.close_window(self.kind) {
            self.downloads.borrow_mut().stop_all();
        }
        // The value at the close counts, so that a change during the run works.
        if let Some(engine) = &self.engine {
            engine.forget_websites_at_close(self.deletes_site_data_on_close());
        }
        self.print_stats();
    }
}

/// Writes the two test pages to a new temporary directory. Returns the directory (it is deleted
/// when dropped) and the address of each page.
fn write_test_pages(wasm: bool) -> std::io::Result<(TempDir, Url, Url)> {
    let directory = tempfile::Builder::new()
        .prefix("preck-shell-check")
        .tempdir()?;
    let write = |name: &str, contents: &str| -> std::io::Result<Url> {
        let path = directory.path().join(name);
        std::fs::write(&path, contents)?;
        Url::from_file_path(&path)
            .map_err(|()| std::io::Error::other("no file address for the path"))
    };
    let one = write("one.html", &page_one(wasm))?;
    let two = write("two.html", PAGE_TWO)?;
    Ok((directory, one, two))
}

/// Writes the page that `--check-smooth` scrolls to a new temporary directory.
fn write_smooth_page() -> std::io::Result<(TempDir, Url)> {
    let directory = tempfile::Builder::new()
        .prefix("preck-shell-smooth")
        .tempdir()?;
    let path = directory.path().join("smooth.html");
    std::fs::write(&path, crate::smooth::page())?;
    let url = Url::from_file_path(&path)
        .map_err(|()| std::io::Error::other("no file address for the path"))?;
    Ok((directory, url))
}

pub(crate) fn save_screenshot(path: &Path, screenshot: &Screenshot) -> Result<String, String> {
    let (width, height) = (screenshot.size.width, screenshot.size.height);
    let pixels = image::RgbaImage::from_raw(width, height, screenshot.rgba.to_vec())
        .ok_or_else(|| "the screenshot has the wrong number of bytes".to_string())?;
    pixels.save(path).map_err(|error| {
        format!(
            "the screenshot could not be saved to {}: {error}",
            path.display()
        )
    })?;
    Ok(format!(
        "a screenshot of the window, {width}x{height} pixels, is in {}",
        path.display()
    ))
}
