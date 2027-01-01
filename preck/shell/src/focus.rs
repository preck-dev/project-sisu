// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which control of the window has the keyboard, and where Tab, Shift+Tab and F6 send it.
//!
//! Iced 0.14 can give the keyboard to a text field and to nothing else: its buttons cannot hold
//! it (`docs/design/accessibility-route.md`, section 5.2, limit 2). So the window keeps its own
//! idea of where the keyboard is, in [`Focus`], moves it here, draws a ring round the control that
//! has it, and tells the accessibility tree (`access.rs`) which node that is. The address field is
//! the one control that is also Iced's own: when the keyboard arrives there, `app.rs` hands it to
//! Iced's field as well, and takes it from the field when it leaves.
//!
//! The order is the one `docs/design/ux-direction.md`, section 8, item 6 asks for: Tab goes
//! through the interface and then into the page, Shift+Tab goes the other way, and F6 jumps
//! between the two. Nothing here knows about Iced, Windows or the engine, so the tests drive the
//! keys themselves.

use crate::access::{BUTTONS, State};
use crate::commands::Command;
use crate::group_menu::Stop as GroupMenuStop;
use crate::menu::{Move as MenuMove, Stop as MenuStop};
use crate::panel::Control;
use crate::permission::Answer;
use crate::permission::question::next_answer;
use crate::sidebar::Entry;
use crate::tab::group::GroupId;
use crate::tab_menu::Stop as TabMenuStop;
use crate::title_bar::WindowButton;

/// A place of the question that a site's request brings up (rules PK3 and PK4 of
/// `docs/design/ux/permission-prompts.md`): its sentence, where the keyboard lands, and its three
/// answers.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum QuestionStop {
    /// The sentence. It is not a control: Enter and Space do nothing there, and it is not in the
    /// round of Tab.
    Sentence,
    Answer(Answer),
}

/// The control that has the keyboard.
///
/// A window opens with the keyboard on the page, as a browser does.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Focus {
    /// The tab with this number.
    Tab(usize),
    /// The label of a group of tabs, before the group's tabs in the order of Tab (rule GR8 of
    /// `docs/design/ux/tab-groups.md`).
    Group(GroupId),
    /// One of the window's three buttons, while it draws its own title bar: after the button
    /// that opens a tab, which stands before them in the row.
    Window(WindowButton),
    /// A button of the toolbar, by the command it sends.
    Button(Command),
    /// The site button, between Reload and the address field (section 9.1 of
    /// `docs/design/ux/site-button.md`).
    Site,
    Address,
    /// The star at the right end of the address field (rule BK1 of
    /// `docs/design/ux/bookmarks.md`): after the field in the order of Tab. A page that is not
    /// kept has a star that cannot be pressed, which Tab skips.
    Star,
    /// The field of the find bar (`docs/design/ux/find-and-zoom.md`, rule FP3). Its buttons are
    /// [`Focus::Button`]s of their commands. The bar is between the line and the page in the
    /// order of Tab, and the field has the keyboard when the bar opens.
    Find,
    /// The heading of the site button's panel, which has the keyboard when the panel opens (rule
    /// SK1). It is not a control: Tab leaves it and does not come back to it (rule SK2).
    Heading,
    /// A control of the site button's panel.
    Panel(Control),
    /// The page. Whatever the keyboard does there is the engine's, which the window does not
    /// pass keys to yet (`docs/shell.md`).
    #[default]
    Page,
    /// A stop of one of the window's own pages (the new tab page and the welcome page, drawn by
    /// the window, `start_page.rs`), counted as `start_page::stops` counts them. These pages
    /// have no engine page behind them to take the keyboard, so their stops stand where the
    /// page stands in the order.
    Stop(usize),
    /// A button of the line under the toolbar (`notice.rs`), by its place in the line: between
    /// the address field and the page in the order of Tab (rule NK6 of
    /// `docs/design/ux/broken-site.md`). The line never takes the keyboard when it appears.
    Line(usize),
    /// The label "Location blocked" beside the site button, after a blocked request that
    /// followed a click (rule PA6 of `docs/design/ux/permission-prompts.md`): after the site
    /// button and before the address field.
    Blocked,
    /// A place of the open question. The question does not take the keyboard when it opens (rule
    /// PK1); F6 goes to it (rule PK2) and Tab goes round its three answers (rule PK4), and it is
    /// not in the round of Tab otherwise.
    Question(QuestionStop),
    /// The button that closes the card that shows a notification (`notification.rs`). The card
    /// does not take the keyboard when it appears; F6 goes to it from the page, and it stands
    /// after the line and before the page in the round of Tab.
    Notification,
    /// The downloads button, after the address field (rule DL5 of `docs/design/ux/downloads.md`),
    /// there from the first download of the window.
    Downloads,
    /// The open drop-down list of the page's `<select>`, on one of its options
    /// (`docs/design/ux/select.md`). `None` in a list with no option that can be chosen.
    Select(Option<usize>),
    /// A control of the box of a page's `alert`, `confirm` or `prompt`
    /// (`docs/design/ux/page-messages.md`), where the page is in the round of Tab.
    Message(crate::page_message::Stop),
    /// A button of the open downloads panel, by its place among the panel's stops
    /// (`download_page::Screen::stops`). While the panel is open Tab goes round them and nothing
    /// else, as it does in the site button's panel (rule DL6).
    Download(usize),
    /// The menu button, the last of the toolbar (rule MN1 of `docs/design/ux/menu.md`).
    MenuButton,
    /// The open menu: one of its controls, or none, when it was opened with the pointer. While
    /// it is open Tab goes round its controls and nothing else (rule MN11).
    Menu(Option<MenuStop>),
    /// The open menu of a tab (rule GR3 of `docs/design/ux/tab-groups.md`): one of its entries,
    /// or none, when it was opened with the pointer. While it is open Tab goes round its entries
    /// and nothing else.
    TabMenu(Option<TabMenuStop>),
    /// The open menu of a group of tabs (rule GR4): the field of the name, a colour or an
    /// entry, or none, when it was opened with the pointer. Tab goes round them.
    GroupMenu(Option<GroupMenuStop>),
    /// An entry of the sidebar of the four pages (`sidebar.rs`): before the page it stands
    /// beside in the order of Tab.
    Side(Entry),
}

impl Focus {
    /// Every control that can take the keyboard now, in the order Tab visits them: the tabs, the
    /// buttons that can be pressed, the address field, and last the page: the stops of one of the
    /// window's own pages, or else the page itself. A button that cannot be pressed is left out,
    /// as browsers leave out a disabled button.
    pub fn order(state: &State) -> Vec<Focus> {
        if let Some(list) = &state.select {
            return list
                .enabled()
                .into_iter()
                .map(|option| Focus::Select(Some(option)))
                .collect();
        }
        if let Some(menu) = &state.group_menu {
            return menu
                .stops()
                .into_iter()
                .map(|stop| Focus::GroupMenu(Some(stop)))
                .collect();
        }
        if let Some(menu) = &state.tab_menu {
            return menu
                .stops()
                .into_iter()
                .map(|stop| Focus::TabMenu(Some(stop)))
                .collect();
        }
        if let Some(menu) = &state.menu {
            return menu
                .stops()
                .into_iter()
                .map(|stop| Focus::Menu(Some(stop)))
                .collect();
        }
        // While the panel is open, Tab stays inside it (rule SK2).
        if let Some(panel) = &state.panel {
            return std::iter::once(Focus::Heading)
                .chain(panel.controls().into_iter().map(Focus::Panel))
                .collect();
        }
        // While the downloads panel is open, Tab stays inside it (rule DL6).
        if let Some(screen) = state.downloads.as_ref().and_then(|bar| bar.panel.as_ref()) {
            return (0..screen.stops().len()).map(Focus::Download).collect();
        }
        (0..state.tabs.len())
            .flat_map(|index| {
                let label = state
                    .groups
                    .iter()
                    .find(|group| group.first == index)
                    .map(|group| Focus::Group(group.id));
                // A folded tab is out of the way (rule GR9).
                let tab = (!state.is_folded_away(index)).then_some(Focus::Tab(index));
                label.into_iter().chain(tab)
            })
            .chain([Focus::Button(Command::NewTab)])
            .chain(
                state
                    .window_buttons
                    .map(|_| WindowButton::ALL.map(Focus::Window))
                    .into_iter()
                    .flatten(),
            )
            .chain(
                BUTTONS
                    .into_iter()
                    .filter(|command| state.enabled(*command))
                    .map(Focus::Button),
            )
            .chain([Focus::Site])
            .chain(state.blocked.is_some().then_some(Focus::Blocked))
            .chain([Focus::Address])
            .chain(state.zoom.map(|_| Focus::Button(Command::ZoomReset)))
            .chain(state.star.available.then_some(Focus::Star))
            .chain(state.downloads.is_some().then_some(Focus::Downloads))
            .chain([Focus::MenuButton])
            .chain((0..state.line.as_ref().map_or(0, |line| line.buttons.len())).map(Focus::Line))
            // The find bar: its field, then its buttons that can be pressed (rule FP3).
            .chain(state.find.as_ref().map(|_| Focus::Find))
            .chain(
                [Command::FindPrevious, Command::FindNext, Command::FindClose]
                    .into_iter()
                    .filter(|command| state.enabled(*command))
                    .map(Focus::Button),
            )
            .chain(state.notification.is_some().then_some(Focus::Notification))
            .chain(
                state
                    .side
                    .iter()
                    .flat_map(|side| side.entries())
                    .map(Focus::Side),
            )
            .chain(if let Some(shown) = &state.page_message {
                // The page waits for its box: the box is where the page was.
                shown.stops().into_iter().map(Focus::Message).collect()
            } else if state.page_stops == 0 {
                vec![Focus::Page]
            } else {
                (0..state.page_stops).map(Focus::Stop).collect()
            })
            .collect()
    }

    /// Where the keyboard goes when a tab has just been shown, if it was in the row of tabs: to
    /// the tab that is shown (`active`), also from the label of a group, which would otherwise be
    /// scrolled back to and could push that tab out of sight (rule TB2). `None` if it was not in
    /// the row.
    pub fn after_showing(self, active: usize) -> Option<Focus> {
        matches!(self, Focus::Tab(_) | Focus::Group(_)).then_some(Focus::Tab(active))
    }

    /// Where the keyboard is when the group `id` has been folded or opened: `self` is where it was
    /// before, `now` where showing another tab has taken it. The group's own label keeps it, so
    /// that the same key opens the group again (rule GR8).
    pub fn after_folding(self, id: GroupId, now: Focus) -> Focus {
        if self == Focus::Group(id) { self } else { now }
    }

    /// The control that really has the keyboard when this one was meant: this one if it can take
    /// it, or else the nearest that can (a button that has just been disabled, a tab that has
    /// just been closed, a stop of a page that has been left).
    pub fn settled(self, state: &State) -> Focus {
        // The question has no place in the round of Tab (rule PK4: the round is its answers),
        // so it is looked at first: it holds the keyboard while it is open, and when it has gone
        // (answered, closed, or its document replaced) the keyboard is in the page unless the
        // window put it back where it was (rule PK7).
        if let Focus::Question(_) = self {
            return if state.question.is_some() {
                self
            } else {
                Focus::Page
            };
        }
        if let Focus::Menu(None) = self &&
            state.menu.is_some()
        {
            return self;
        }
        if let Focus::Select(None) = self &&
            state.select.is_some()
        {
            return self;
        }
        if let Focus::TabMenu(None) = self &&
            state.tab_menu.is_some()
        {
            return self;
        }
        if let Focus::GroupMenu(None) = self &&
            state.group_menu.is_some()
        {
            return self;
        }
        let order = Focus::order(state);
        if order.contains(&self) {
            return self;
        }
        match self {
            Focus::Tab(_) | Focus::Group(_) => order
                .iter()
                .rev()
                .find(|focus| matches!(focus, Focus::Tab(_)))
                .copied()
                .unwrap_or(Focus::Address),
            // A button of the find bar that can no longer be pressed, or has gone with the bar:
            // the keyboard is in the field while the bar is there, and in the page when it is not.
            Focus::Button(Command::FindPrevious | Command::FindNext | Command::FindClose) => {
                if state.find.is_some() {
                    Focus::Find
                } else {
                    Focus::Page
                }
            },
            Focus::Window(_) |
            Focus::Button(_) |
            Focus::Site |
            Focus::Address |
            Focus::Star |
            Focus::Stop(_) => Focus::Address,
            // The bar has been closed under the field: the keyboard is in the page.
            Focus::Find => Focus::Page,
            // The label that stood beside the site button has gone: the keyboard is on the
            // button, which is where it can go next.
            Focus::Blocked => Focus::Site,
            Focus::MenuButton => Focus::MenuButton,
            // The menu of a group has gone: the keyboard is on the shown tab.
            Focus::GroupMenu(_) => state
                .group_menu
                .as_ref()
                .map_or(Focus::Tab(state.active_tab), |_| {
                    Focus::GroupMenu(Some(GroupMenuStop::Name))
                }),
            // The box has gone: the keyboard is in the page. Or it has changed, and what had
            // the keyboard is not there.
            Focus::Message(_) => state
                .page_message
                .as_ref()
                .map_or(Focus::Page, |shown| Focus::Message(shown.first())),
            // The drop-down list has gone: the keyboard is in the page. Or what had it in the
            // list is no longer offered.
            Focus::Select(_) => state
                .select
                .as_ref()
                .map_or(Focus::Page, |list| Focus::Select(list.current)),
            // The menu of a tab has gone: the keyboard is on the shown tab. Or what had it in
            // the menu is no longer offered.
            Focus::TabMenu(_) => state
                .tab_menu
                .as_ref()
                .map_or(Focus::Tab(state.active_tab), |menu| {
                    Focus::TabMenu(menu.first())
                }),
            // The menu has gone: the keyboard is on its button. Or what had it in the menu can no
            // longer be used.
            Focus::Menu(_) => state
                .menu
                .as_ref()
                .map_or(Focus::MenuButton, |menu| Focus::Menu(menu.first())),
            Focus::Question(_) => Focus::Page,
            // The line has gone (it was closed, or the tab shows another document): the keyboard
            // is in the page (rule NK5), where a button that is gone cannot keep it.
            Focus::Line(_) => Focus::Page,
            // The card has gone (it was closed): the keyboard is in the page.
            Focus::Notification => Focus::Page,
            // The sidebar has gone with its page.
            Focus::Side(_) => Focus::Page,
            // The downloads panel changed under the keyboard: it goes to the first button; if
            // the panel is shut, the keyboard is on the downloads button, and if the button has
            // gone (it is only there while the window has had a download), in the address field.
            Focus::Download(_) | Focus::Downloads
                if state
                    .downloads
                    .as_ref()
                    .is_some_and(|bar| bar.panel.is_some()) =>
            {
                Focus::Download(0)
            },
            Focus::Download(_) | Focus::Downloads if state.downloads.is_some() => Focus::Downloads,
            Focus::Download(_) | Focus::Downloads => Focus::Address,
            // The panel has changed under the keyboard: it goes back to the heading, and if the
            // panel has gone, to the site button (rule SK3).
            Focus::Heading | Focus::Panel(_) if state.panel.is_some() => Focus::Heading,
            Focus::Heading | Focus::Panel(_) => Focus::Site,
            // The page has the keyboard, but the window's own page has nothing of it to show:
            // the page is where the keyboard is when nothing else is, and Tab goes on from there
            // into the page's first stop.
            // A page that waits for its box has no keyboard: the box has it.
            Focus::Page => state
                .page_message
                .as_ref()
                .map_or(Focus::Page, |shown| Focus::Message(shown.first())),
        }
    }

    /// Where Tab goes from here. After the page it comes round to the first control.
    pub fn next(self, state: &State) -> Focus {
        self.step(state, 1)
    }

    /// Where Shift+Tab goes from here. Before the first control it comes round to the page.
    pub fn previous(self, state: &State) -> Focus {
        self.step(state, -1)
    }

    fn step(self, state: &State, by: isize) -> Focus {
        // In the question Tab goes round its three answers, and from the sentence, which is not
        // in the round, to the first (Tab) or the last (Shift+Tab) (rule PK4).
        if let Focus::Question(stop) = self.settled(state) {
            let from = match stop {
                QuestionStop::Sentence => None,
                QuestionStop::Answer(answer) => Some(answer),
            };
            return Focus::Question(QuestionStop::Answer(next_answer(from, by < 0)));
        }
        if let (Some(menu), Focus::Menu(here)) = (&state.menu, self.settled(state)) {
            let to = if by > 0 {
                MenuMove::Tab
            } else {
                MenuMove::ShiftTab
            };
            return Focus::Menu(menu.step(here, to));
        }
        let order = Focus::order(state);
        let here = match self.settled(state) {
            // The page of a window's own page, with no stop of it chosen, stands at the end of
            // the toolbar, after the menu button: Tab goes to its first stop (or to the line's
            // buttons, if there is a line), and Shift+Tab to what stands before the first stop,
            // which is the menu button when nothing else is there.
            Focus::Page if state.page_stops > 0 => {
                if by > 0 {
                    Focus::MenuButton
                } else {
                    Focus::Stop(0)
                }
            },
            here => here,
        };
        // With the downloads panel open the round is its buttons: from anywhere else Tab goes to
        // the first and Shift+Tab to the last.
        if !order.is_empty() &&
            !order.contains(&here) &&
            state
                .downloads
                .as_ref()
                .is_some_and(|bar| bar.panel.is_some())
        {
            return if by > 0 {
                order[0]
            } else {
                order[order.len() - 1]
            };
        }
        if state.panel.is_some() {
            // The heading is where the keyboard starts, and is not in the round: Tab goes to the
            // first control, Shift+Tab to the last, and from the last Tab goes to the first.
            let controls = &order[1..];
            let Some(last) = controls.len().checked_sub(1) else {
                return Focus::Heading;
            };
            return match controls.iter().position(|focus| *focus == here) {
                Some(index) => {
                    controls[(index as isize + by).rem_euclid(last as isize + 1) as usize]
                },
                None if by > 0 => controls[0],
                None => controls[last],
            };
        }
        let index = order.iter().position(|focus| *focus == here).unwrap_or(0);
        let count = order.len() as isize;
        order[(index as isize + by).rem_euclid(count) as usize]
    }

    /// Where F6 goes from here: from the page to the address field, and from anywhere in the
    /// interface to the page.
    pub fn switched(self) -> Focus {
        match self {
            Focus::Page | Focus::Stop(_) | Focus::Message(_) => Focus::Address,
            _ => Focus::Page,
        }
    }

    /// Whether the control is part of the interface and not the page.
    pub fn is_interface(self) -> bool {
        !matches!(self, Focus::Page | Focus::Stop(_) | Focus::Message(_))
    }

    /// The command of the button, if this is one.
    pub fn button(self) -> Option<Command> {
        match self {
            Focus::Button(command) => Some(command),
            _ => None,
        }
    }
}

/// Something that may change whether the ring of the keyboard is drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    /// A key the window acted on. `travels` is one whose whole work is to move the keyboard (Tab,
    /// Shift+Tab, F6, an arrow among choices); `moved` says that the keyboard is now elsewhere,
    /// whatever the key was (a shortcut, Escape, Enter).
    Key { travels: bool, moved: bool },
    /// A mouse button or a finger went down.
    Pointer,
    /// An assistive tool asked for the keyboard to be put on a control: the person is to see
    /// where it went.
    AssistiveTool,
    /// A page of the web began or finished loading, with the keyboard here.
    Loaded(Focus),
}

/// Whether the keyboard was the last to move the keyboard's place, after `cause`; the ring is
/// drawn only then. `before` is what it was. A text field shows that it is in use either way
/// (`paint.rs`, `field_ring`).
pub fn led_by_keyboard(before: bool, cause: Cause) -> bool {
    match cause {
        Cause::Key { travels, moved } => before || travels || moved,
        Cause::Pointer => false,
        Cause::AssistiveTool => true,
        // The ring round a page that has just arrived goes; one on a control stays, so that a
        // page that reloads by itself takes nothing from a person at the toolbar.
        Cause::Loaded(focus) => before && focus.is_interface(),
    }
}

/// Where the keyboard goes when a command is run, if the command moves it. `state.focus` is where
/// it is now.
pub fn after(command: Command, state: &State) -> Option<Focus> {
    let here = state.focus.settled(state);
    match command {
        Command::NextControl => Some(here.next(state)),
        Command::PreviousControl => Some(here.previous(state)),
        Command::SwitchPane => Some(match here {
            // With a question open, F6 goes page, question, toolbar, page (rule PK2): from the
            // question to the toolbar, and from the page to the question's sentence. With a card
            // that shows a notification it goes on from the question to the card, and from the
            // page to the card when no question is open, and from the card to the toolbar.
            Focus::Question(_) if state.notification.is_some() => Focus::Notification,
            Focus::Question(_) | Focus::Notification => Focus::Address,
            Focus::Page | Focus::Stop(_) if state.question.is_some() => {
                Focus::Question(QuestionStop::Sentence)
            },
            Focus::Page | Focus::Stop(_) if state.notification.is_some() => Focus::Notification,
            // With a line shown, F6 goes toolbar, line, page (rule NK6).
            Focus::Tab(_) |
            Focus::Group(_) |
            Focus::Button(_) |
            Focus::Site |
            Focus::Address |
            Focus::Star |
            Focus::MenuButton
                if state.line.is_some() =>
            {
                Focus::Line(0)
            },
            // From the interface to the page it goes through the find bar, if one is open.
            Focus::Tab(_) |
            Focus::Group(_) |
            Focus::Button(_) |
            Focus::Site |
            Focus::Address |
            Focus::Star |
            Focus::MenuButton
                if state.find.is_some() =>
            {
                Focus::Find
            },
            _ => match here.switched() {
                // On one of the window's own pages the keyboard goes to its first stop.
                Focus::Page if state.page_stops > 0 => Focus::Stop(0),
                there => there,
            },
        }),
        Command::FocusAddress => Some(Focus::Address),
        Command::Back |
        Command::Forward |
        Command::Reload |
        Command::GoToAddress |
        Command::Cancel |
        Command::PressFocused |
        Command::ShowSiteInformation |
        Command::ToggleBlocking |
        Command::OpenSettings |
        Command::BookmarkPage |
        Command::ShowBookmarks |
        Command::ShowHistory |
        Command::ClearBrowsingData |
        Command::NewTab |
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
        Command::FindNext |
        Command::FindPrevious |
        Command::FindClose |
        Command::ZoomIn |
        Command::ZoomOut |
        Command::ZoomReset => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::GroupFact;
    use crate::commands::{Key, Shortcut};
    use crate::download_page::Bar;
    use crate::panel::{Facts, Panel, View};
    use crate::site::Connection;
    use crate::site_button::Blocking;
    use crate::zoom::Indicator;

    fn state() -> State {
        State {
            title: "Page one - Preck".to_owned(),
            tabs: vec!["Page one".to_owned()],
            can_go_back: true,
            can_go_forward: true,
            can_reload: true,
            stop: false,
            address: "https://example.org/".to_owned(),
            ..State::default()
        }
    }

    fn press(shift: bool, key: Key) -> Shortcut {
        Shortcut {
            ctrl: false,
            alt: false,
            shift,
            key,
        }
    }

    /// Presses a key as the window would: finds its command, and moves the keyboard if the
    /// command does.
    fn key(state: &mut State, shortcut: Shortcut) {
        let command = Command::for_shortcut(shortcut).expect("a key that the window knows");
        if let Some(next) = after(command, state) {
            state.focus = next;
        }
    }

    #[test]
    fn tab_goes_through_the_interface_in_order_and_then_into_the_page() {
        let mut state = state();
        state.focus = Focus::Tab(0);
        let mut visited = vec![state.focus];
        for _ in 0..8 {
            key(&mut state, press(false, Key::Tab));
            visited.push(state.focus);
        }
        assert_eq!(
            visited,
            [
                Focus::Tab(0),
                Focus::Button(Command::NewTab),
                Focus::Button(Command::Back),
                Focus::Button(Command::Forward),
                Focus::Button(Command::Reload),
                Focus::Site,
                Focus::Address,
                Focus::MenuButton,
                Focus::Page,
            ]
        );
    }

    #[test]
    fn tab_after_the_page_comes_round_to_the_first_control() {
        let mut state = state();
        assert_eq!(state.focus, Focus::Page);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Tab(0));
    }

    #[test]
    fn shift_tab_goes_back_through_the_same_controls() {
        let mut state = state();
        state.focus = Focus::Page;
        let mut visited = vec![state.focus];
        let mut forwards = Focus::order(&state);
        for _ in 1..forwards.len() {
            key(&mut state, press(true, Key::Tab));
            visited.push(state.focus);
        }
        forwards.reverse();
        assert_eq!(visited, forwards);
        // And before the first control comes the page.
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::Page);
    }

    #[test]
    fn a_full_round_of_tab_and_of_shift_tab_ends_where_it_began() {
        let mut state = state();
        state.focus = Focus::Button(Command::Forward);
        let count = Focus::order(&state).len();
        for _ in 0..count {
            key(&mut state, press(false, Key::Tab));
        }
        assert_eq!(state.focus, Focus::Button(Command::Forward));
        for _ in 0..count {
            key(&mut state, press(true, Key::Tab));
        }
        assert_eq!(state.focus, Focus::Button(Command::Forward));
    }

    #[test]
    fn f6_jumps_between_the_interface_and_the_page() {
        let mut state = state();
        state.focus = Focus::Button(Command::Reload);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Page);
        // From the page it goes to the address field, as in Firefox and Chrome.
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Address);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Page);
        // From any control of the interface it goes to the page.
        for here in Focus::order(&state) {
            if here.is_interface() {
                state.focus = here;
                key(&mut state, press(false, Key::F6));
                assert_eq!(state.focus, Focus::Page, "from {here:?}");
            }
        }
    }

    #[test]
    fn ctrl_l_puts_the_keyboard_in_the_address_field_from_anywhere() {
        let mut state = state();
        for here in Focus::order(&state) {
            state.focus = here;
            key(
                &mut state,
                Shortcut {
                    ctrl: true,
                    alt: false,
                    shift: false,
                    key: Key::Char('l'),
                },
            );
            assert_eq!(state.focus, Focus::Address, "from {here:?}");
        }
    }

    #[test]
    fn a_button_that_cannot_be_pressed_is_skipped() {
        let mut state = state();
        state.can_go_back = false;
        state.can_go_forward = false;
        state.focus = Focus::Tab(0);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Button(Command::NewTab));
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Button(Command::Reload));
        assert!(!Focus::order(&state).contains(&Focus::Button(Command::Back)));
        assert!(!Focus::order(&state).contains(&Focus::Button(Command::Forward)));
    }

    #[test]
    fn a_control_that_has_gone_is_replaced_by_one_near_it() {
        let mut state = state();
        state.can_go_back = false;
        assert_eq!(Focus::Button(Command::Back).settled(&state), Focus::Address);
        assert_eq!(Focus::Tab(3).settled(&state), Focus::Tab(0));
        assert_eq!(Focus::Page.settled(&state), Focus::Page);
        // The next control after one that has gone is still found.
        state.focus = Focus::Button(Command::Back);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::MenuButton);
    }

    /// Sketch 12 of the design: the tabs and the button that opens one, Back and Reload
    /// (Forward cannot be pressed), the site button, the address, the zoom, the star, the
    /// downloads, and only then what follows the toolbar.
    #[test]
    fn the_order_of_the_toolbar_is_that_of_the_design() {
        let mut state = state();
        state.can_go_back = true;
        state.can_go_forward = false;
        state.zoom = Some(Indicator {
            percent: 125,
            default_percent: 100,
        });
        state.star.available = true;
        state.downloads = Some(Bar {
            name: String::new(),
            fraction: None,
            failed: false,
            running: false,
            panel: None,
        });
        let order = Focus::order(&state);
        let from = order
            .iter()
            .position(|focus| *focus == Focus::Button(Command::NewTab))
            .expect("the button that opens a tab");
        assert_eq!(
            order[from..from + 9],
            [
                Focus::Button(Command::NewTab),
                Focus::Button(Command::Back),
                Focus::Button(Command::Reload),
                Focus::Site,
                Focus::Address,
                Focus::Button(Command::ZoomReset),
                Focus::Star,
                Focus::Downloads,
                Focus::MenuButton,
            ]
        );
    }

    #[test]
    fn every_control_that_the_window_draws_is_visited() {
        let mut state = state();
        state.tabs = vec!["One".to_owned(), "Two".to_owned()];
        let mut seen = Vec::new();
        state.focus = Focus::Page;
        for _ in 0..Focus::order(&state).len() {
            key(&mut state, press(false, Key::Tab));
            seen.push(state.focus);
        }
        for expected in [
            Focus::Tab(0),
            Focus::Tab(1),
            Focus::Button(Command::Back),
            Focus::Button(Command::Forward),
            Focus::Button(Command::Reload),
            Focus::Site,
            Focus::Address,
            Focus::Page,
        ] {
            assert!(seen.contains(&expected), "{expected:?} was not reached");
        }
        // Every button of the toolbar is among them.
        for command in BUTTONS {
            assert!(seen.contains(&Focus::Button(command)));
        }
    }

    #[test]
    fn the_keys_that_are_not_keyboard_moves_leave_the_keyboard_where_it_is() {
        let mut state = state();
        state.focus = Focus::Button(Command::Reload);
        for command in [
            Command::Back,
            Command::Forward,
            Command::Reload,
            Command::GoToAddress,
            Command::Cancel,
            Command::PressFocused,
            Command::ShowSiteInformation,
            Command::ToggleBlocking,
            Command::OpenSettings,
            Command::BookmarkPage,
            Command::ShowBookmarks,
            Command::ShowHistory,
            Command::ClearBrowsingData,
        ] {
            assert_eq!(after(command, &state), None, "{command:?}");
        }
    }

    /// The state with the panel open, as `app.rs` leaves it when the button is pressed.
    fn with_panel() -> State {
        let page = Facts {
            address: "https://www.example.org/",
            connection: Connection::Encrypted,
            blocking: Some(Blocking::On),
            count: 2,
            waiting: None,
            view: View::Main,
            list: None,
            open: &[],
        };
        State {
            panel: Some(Panel::new(&page)),
            focus: Focus::Heading,
            ..state()
        }
    }

    #[test]
    fn the_site_button_is_reached_after_reload_and_before_the_address_field() {
        let mut state = state();
        state.focus = Focus::Button(Command::Reload);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Site);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Address);
        // From the address field, Shift+Tab reaches it in one press.
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::Site);
    }

    #[test]
    fn tab_stays_inside_the_panel_and_comes_round_to_its_first_control() {
        // Rules SK1 and SK2, and the self-check of section 11.3: focus is on the heading; Tab as
        // many times as the panel has controls, plus one, and it is on the first control again.
        let mut state = with_panel();
        let controls = state.panel.as_ref().expect("a panel").controls();
        assert!(controls.len() >= 2);
        assert_eq!(state.focus, Focus::Heading);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Panel(controls[0]));
        for _ in 0..controls.len() {
            key(&mut state, press(false, Key::Tab));
        }
        assert_eq!(state.focus, Focus::Panel(controls[0]));
        // Nothing the keyboard visits is outside the panel, the heading is not visited again, and
        // Shift+Tab from the first goes to the last.
        key(&mut state, press(true, Key::Tab));
        assert_eq!(
            state.focus,
            Focus::Panel(*controls.last().expect("a control"))
        );
        assert!(
            Focus::order(&state)
                .iter()
                .all(|focus| matches!(focus, Focus::Heading | Focus::Panel(_)))
        );
    }

    #[test]
    fn f6_from_the_panel_goes_to_the_page() {
        let mut state = with_panel();
        for here in Focus::order(&state) {
            state.focus = here;
            key(&mut state, press(false, Key::F6));
            assert_eq!(state.focus, Focus::Page, "from {here:?}");
        }
    }

    #[test]
    fn the_keyboard_goes_back_to_the_site_button_when_the_panel_has_gone() {
        let mut state = with_panel();
        state.focus = Focus::Panel(Control::Switch);
        state.panel = None;
        assert_eq!(state.focus.settled(&state), Focus::Site);
    }

    /// The welcome page: three stops stand where the page stands.
    fn welcome() -> State {
        State {
            tabs: vec!["Welcome".to_owned()],
            page_stops: 3,
            ..State::default()
        }
    }

    #[test]
    fn the_stops_of_a_window_page_take_the_place_of_the_page_in_the_order() {
        let state = welcome();
        assert_eq!(
            Focus::order(&state),
            [
                Focus::Tab(0),
                Focus::Button(Command::NewTab),
                Focus::Site,
                Focus::Address,
                Focus::MenuButton,
                Focus::Stop(0),
                Focus::Stop(1),
                Focus::Stop(2),
            ]
        );
    }

    #[test]
    fn tab_goes_from_the_address_field_through_every_stop_and_round() {
        let mut state = welcome();
        state.focus = Focus::MenuButton;
        let mut visited = Vec::new();
        for _ in 0..4 {
            key(&mut state, press(false, Key::Tab));
            visited.push(state.focus);
        }
        assert_eq!(
            visited,
            [
                Focus::Stop(0),
                Focus::Stop(1),
                Focus::Stop(2),
                Focus::Tab(0)
            ]
        );
    }

    #[test]
    fn a_window_page_that_opens_with_the_keyboard_on_it_goes_to_its_first_stop() {
        // A window opens with the keyboard on the page, and the welcome page does not take it.
        // The page stands where the toolbar ends, after the menu button, so the first Tab is
        // the first stop and the first Shift+Tab is the button before.
        let mut state = welcome();
        assert_eq!(state.focus, Focus::Page);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Stop(0));
    }

    #[test]
    fn shift_tab_from_a_window_page_with_no_stop_chosen_goes_to_the_menu_button() {
        // The page stands after the menu button: that is the button before it (issue #472,
        // review of W1).
        let mut state = welcome();
        assert_eq!(state.focus, Focus::Page);
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::MenuButton);
    }

    #[test]
    fn shift_tab_goes_back_through_the_stops_to_the_address_field() {
        let mut state = welcome();
        state.focus = Focus::Stop(1);
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::Stop(0));
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::MenuButton);
    }

    #[test]
    fn f6_goes_to_the_first_stop_and_back_to_the_address_field() {
        let mut state = welcome();
        state.focus = Focus::Address;
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Stop(0));
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Address);
    }

    #[test]
    fn a_stop_of_a_page_that_has_been_left_gives_the_keyboard_to_the_address_field() {
        let mut state = welcome();
        state.page_stops = 0;
        assert_eq!(Focus::Stop(2).settled(&state), Focus::Address);
    }

    #[test]
    fn a_window_page_with_no_stop_has_the_page_as_its_last_control() {
        // The new tab page, with nothing pinned.
        let state = State {
            tabs: vec!["New tab".to_owned()],
            ..State::default()
        };
        assert_eq!(
            Focus::order(&state),
            [
                Focus::Tab(0),
                Focus::Button(Command::NewTab),
                Focus::Site,
                Focus::Address,
                Focus::MenuButton,
                Focus::Page
            ]
        );
    }

    /// The line for a kind of address, which has two buttons, or the plain line, which has one.
    fn with_line(buttons: &[crate::broken::line::Button]) -> State {
        State {
            line: Some(crate::notice::Row {
                sentence: "This browser cannot open ftp addresses.".to_owned(),
                buttons: buttons.to_vec(),
                copied: false,
            }),
            ..state()
        }
    }

    const BOTH: [crate::broken::line::Button; 2] = [
        crate::broken::line::Button::Copy,
        crate::broken::line::Button::Close,
    ];

    #[test]
    fn the_buttons_of_the_line_stand_after_the_address_field_and_before_the_page() {
        // Rule NK6: after the last control of the toolbar and before the page.
        let state = with_line(&BOTH);
        assert_eq!(
            Focus::order(&state),
            [
                Focus::Tab(0),
                Focus::Button(Command::NewTab),
                Focus::Button(Command::Back),
                Focus::Button(Command::Forward),
                Focus::Button(Command::Reload),
                Focus::Site,
                Focus::Address,
                Focus::MenuButton,
                Focus::Line(0),
                Focus::Line(1),
                Focus::Page,
            ]
        );
        // Runs 1 and 2 of section 12.3: from the last button of the toolbar, Tab, Tab is the
        // second button of the line and then the page.
        let mut state = state;
        state.focus = Focus::MenuButton;
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Line(0));
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Line(1));
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Page);
        // Run 33: Shift+Tab goes back the same way.
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::Line(1));
        key(&mut state, press(true, Key::Tab));
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::MenuButton);
    }

    #[test]
    fn the_line_with_one_button_has_one_stop() {
        let state = with_line(&[crate::broken::line::Button::Close]);
        assert!(Focus::order(&state).contains(&Focus::Line(0)));
        assert!(!Focus::order(&state).contains(&Focus::Line(1)));
    }

    #[test]
    fn the_line_does_not_take_the_keyboard_when_it_appears() {
        // The keyboard is where it was, whatever the line does (rule NK6).
        for here in [Focus::Page, Focus::Address, Focus::Button(Command::Reload)] {
            let mut state = with_line(&BOTH);
            state.focus = here;
            assert_eq!(state.focus.settled(&state), here);
        }
    }

    #[test]
    fn f6_goes_from_the_toolbar_to_the_line_and_from_the_line_to_the_page() {
        let mut state = with_line(&BOTH);
        state.focus = Focus::Button(Command::Reload);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Line(0));
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Page);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Address);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Line(0));
        // From the second button of the line it goes to the page too.
        state.focus = Focus::Line(1);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Page);
    }

    #[test]
    fn f6_is_as_it_was_where_no_line_is_shown() {
        let mut state = state();
        for here in Focus::order(&state) {
            if here.is_interface() {
                state.focus = here;
                key(&mut state, press(false, Key::F6));
                assert_eq!(state.focus, Focus::Page, "from {here:?}");
            }
        }
    }

    #[test]
    fn a_line_that_is_closed_gives_the_keyboard_to_the_page() {
        // Rule NK5: a button that is gone cannot keep it.
        let mut state = with_line(&BOTH);
        state.focus = Focus::Line(1);
        state.line = None;
        assert_eq!(state.focus.settled(&state), Focus::Page);
        // The line has one button now: the second is gone.
        let mut state = with_line(&[crate::broken::line::Button::Close]);
        state.focus = Focus::Line(1);
        assert_eq!(state.focus.settled(&state), Focus::Page);
    }

    #[test]
    fn the_line_comes_before_the_stops_of_a_page_of_the_window() {
        let mut state = State {
            page_stops: 2,
            ..with_line(&BOTH)
        };
        let order = Focus::order(&state);
        let after_address = order
            .iter()
            .position(|focus| *focus == Focus::MenuButton)
            .expect("the last button of the toolbar");
        assert_eq!(
            order[after_address + 1..],
            [
                Focus::Line(0),
                Focus::Line(1),
                Focus::Stop(0),
                Focus::Stop(1)
            ]
        );
        state.focus = Focus::Line(1);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Stop(0));
        // F6 from the line goes to the first stop of the page.
        state.focus = Focus::Line(0);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Stop(0));
    }

    /// The window with a question open for the location, and the keyboard in the page.
    fn with_question() -> State {
        State {
            question: Some(crate::permission::Question::new(
                &[crate::permission::Kind::Location],
                "example.org",
                false,
                None,
            )),
            ..state()
        }
    }

    fn at(stop: QuestionStop) -> Focus {
        Focus::Question(stop)
    }

    #[test]
    fn the_question_does_not_take_the_keyboard_and_is_not_in_the_round_of_tab() {
        // Rules PK1 and PK4: the keyboard stays where it was, and Tab from the address field goes
        // to the page, not into the question.
        let mut state = with_question();
        assert_eq!(state.focus.settled(&state), Focus::Page);
        assert!(
            !Focus::order(&state)
                .iter()
                .any(|focus| matches!(focus, Focus::Question(_)))
        );
        state.focus = Focus::MenuButton;
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Page);
    }

    #[test]
    fn f6_goes_from_the_page_to_the_question_then_to_the_toolbar_then_to_the_page() {
        // Rule PK2 and the runs 3 and 9 of section 11.3.
        let mut state = with_question();
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, at(QuestionStop::Sentence));
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Address);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Page);
        // And from any control of the toolbar the page is next, as always.
        state.focus = Focus::Button(Command::Reload);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Page);
    }

    #[test]
    fn tab_goes_round_the_three_answers_from_the_sentence_and_does_not_leave() {
        // Rule PK4 and the runs 4, 5, 6 and 7 of section 11.3.
        let mut state = with_question();
        state.focus = at(QuestionStop::Sentence);
        let mut visited = Vec::new();
        for _ in 0..4 {
            key(&mut state, press(false, Key::Tab));
            visited.push(state.focus);
        }
        assert_eq!(
            visited,
            [
                at(QuestionStop::Answer(Answer::Block)),
                at(QuestionStop::Answer(Answer::Once)),
                at(QuestionStop::Answer(Answer::Always)),
                at(QuestionStop::Answer(Answer::Block)),
            ]
        );
        // Backwards from the sentence is the last answer, and from the first it is the last.
        state.focus = at(QuestionStop::Sentence);
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, at(QuestionStop::Answer(Answer::Always)));
        state.focus = at(QuestionStop::Answer(Answer::Block));
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, at(QuestionStop::Answer(Answer::Always)));
    }

    #[test]
    fn a_question_that_has_gone_gives_the_keyboard_to_the_page() {
        // Rule PK7 puts it back where it was; the window does that when it closes the question,
        // and this is for a question that went with its document.
        let mut state = with_question();
        state.focus = at(QuestionStop::Answer(Answer::Once));
        assert_eq!(state.focus.settled(&state), state.focus);
        state.question = None;
        assert_eq!(state.focus.settled(&state), Focus::Page);
    }

    /// Rule PA6: the label after a blocked request stands after the site button and before the
    /// address field, so that Shift+Tab from the address field takes two presses to the button.
    #[test]
    fn the_label_after_a_blocked_request_stands_between_the_site_button_and_the_address_field() {
        let mut state = State {
            blocked: Some("Location blocked".to_owned()),
            ..state()
        };
        let order = Focus::order(&state);
        let site = order
            .iter()
            .position(|focus| *focus == Focus::Site)
            .expect("the site button");
        assert_eq!(order[site + 1], Focus::Blocked);
        assert_eq!(order[site + 2], Focus::Address);
        state.focus = Focus::Address;
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::Blocked);
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::Site);
        // The label goes: the keyboard is on the button.
        state.focus = Focus::Blocked;
        state.blocked = None;
        assert_eq!(state.focus.settled(&state), Focus::Site);
        // Without the label the order is as it was.
        assert!(!Focus::order(&state).contains(&Focus::Blocked));
    }

    /// The window with a notification shown, and the keyboard in the page.
    fn with_notification() -> State {
        State {
            notification: Some(crate::notification::Shown {
                host: "example.org".to_owned(),
                title: "Hello".to_owned(),
                body: String::new(),
                waiting: 0,
            }),
            ..state()
        }
    }

    #[test]
    fn the_notification_does_not_take_the_keyboard_and_stands_before_the_page_in_the_round_of_tab()
    {
        let mut state = with_notification();
        assert_eq!(state.focus.settled(&state), Focus::Page);
        let order = Focus::order(&state);
        assert_eq!(order[order.len() - 2], Focus::Notification);
        assert_eq!(order[order.len() - 1], Focus::Page);
        state.focus = Focus::MenuButton;
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Notification);
        key(&mut state, press(false, Key::Tab));
        assert_eq!(state.focus, Focus::Page);
        key(&mut state, press(true, Key::Tab));
        assert_eq!(state.focus, Focus::Notification);
        // Without a notification the order is as it was.
        state.notification = None;
        assert!(!Focus::order(&state).contains(&Focus::Notification));
    }

    #[test]
    fn f6_goes_from_the_page_to_the_notification_then_to_the_toolbar_then_to_the_page() {
        let mut state = with_notification();
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Notification);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Address);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Page);
    }

    #[test]
    fn f6_with_a_question_and_a_notification_goes_to_the_question_first() {
        let mut state = State {
            question: with_question().question,
            ..with_notification()
        };
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, at(QuestionStop::Sentence));
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Notification);
        key(&mut state, press(false, Key::F6));
        assert_eq!(state.focus, Focus::Address);
    }

    #[test]
    fn a_notification_that_is_closed_gives_the_keyboard_to_the_page() {
        let mut state = with_notification();
        state.focus = Focus::Notification;
        assert_eq!(state.focus.settled(&state), Focus::Notification);
        state.notification = None;
        assert_eq!(state.focus.settled(&state), Focus::Page);
    }

    fn with_sidebar() -> State {
        State {
            side: Some(crate::sidebar::Sidebar {
                current: crate::sidebar::Current::Bookmarks,
                bookmarks: 0,
                downloads: 0,
                version: String::new(),
            }),
            ..state()
        }
    }

    #[test]
    fn the_sidebar_comes_after_the_toolbar_and_before_the_page() {
        let order = Focus::order(&with_sidebar());
        let at = order
            .iter()
            .position(|focus| *focus == Focus::MenuButton)
            .unwrap();
        let side = &order[at + 1..order.len() - 1];
        assert_eq!(side.len(), 10);
        assert_eq!(side[0], Focus::Side(Entry::Bookmarks));
        assert_eq!(side[2], Focus::Side(Entry::Downloads));
        assert_eq!(order.last(), Some(&Focus::Page));
    }

    #[test]
    fn a_sidebar_that_has_gone_leaves_the_keyboard_in_the_page() {
        let entry = Focus::Side(Entry::History);
        assert_eq!(entry.settled(&with_sidebar()), entry);
        assert_eq!(entry.settled(&state()), Focus::Page);
    }

    /// A click, as the window notes it.
    const CLICK: Cause = Cause::Pointer;

    /// A key that moved the keyboard, or one whose work is to move it.
    fn moving_key(travels: bool) -> Cause {
        Cause::Key {
            travels,
            moved: !travels,
        }
    }

    #[test]
    fn a_press_of_the_pointer_takes_the_ring_and_a_key_that_moves_brings_it() {
        // By mouse: none, whatever it was before.
        assert!(!led_by_keyboard(true, CLICK));
        // By keyboard: there, whether the key travels (Tab) or moved it (a shortcut).
        for travels in [true, false] {
            assert!(led_by_keyboard(false, moving_key(travels)));
        }
    }

    #[test]
    fn a_key_that_moves_nothing_changes_nothing() {
        let typed = Cause::Key {
            travels: false,
            moved: false,
        };
        assert!(!led_by_keyboard(false, typed));
        assert!(led_by_keyboard(true, typed));
    }

    #[test]
    fn a_page_that_has_loaded_has_no_ring_and_a_button_keeps_its_own() {
        assert!(!led_by_keyboard(true, Cause::Loaded(Focus::Page)));
        assert!(!led_by_keyboard(true, Cause::Loaded(Focus::Stop(0))));
        assert!(led_by_keyboard(
            true,
            Cause::Loaded(Focus::Button(Command::Reload))
        ));
        assert!(!led_by_keyboard(
            false,
            Cause::Loaded(Focus::Button(Command::Reload))
        ));
    }

    #[test]
    fn an_assistive_tool_that_moves_the_keyboard_is_shown_where_to() {
        assert!(led_by_keyboard(false, Cause::AssistiveTool));
    }

    /// Three tabs, the last two in a group.
    fn grouped(folded: bool) -> State {
        State {
            tabs: vec!["One".to_owned(), "Two".to_owned(), "Three".to_owned()],
            groups: vec![GroupFact {
                id: 7,
                name: "Research".to_owned(),
                folded,
                first: 1,
                count: 2,
            }],
            ..state()
        }
    }

    #[test]
    fn a_label_is_before_its_tabs_and_tab_does_not_stop_on_a_folded_one() {
        let row = |folded| -> Vec<Focus> {
            Focus::order(&grouped(folded))
                .into_iter()
                .take_while(|focus| *focus != Focus::Button(Command::NewTab))
                .collect()
        };
        assert_eq!(
            row(false),
            [Focus::Tab(0), Focus::Group(7), Focus::Tab(1), Focus::Tab(2)]
        );
        assert_eq!(row(true), [Focus::Tab(0), Focus::Group(7)]);
        // A folded tab that had the keyboard gives it up, and a label that is gone too.
        assert_eq!(Focus::Tab(2).settled(&grouped(true)), Focus::Tab(0));
        assert_eq!(Focus::Group(7).settled(&grouped(true)), Focus::Group(7));
        assert!(matches!(
            Focus::Group(8).settled(&grouped(false)),
            Focus::Tab(_)
        ));
    }

    #[test]
    fn showing_a_tab_takes_the_keyboard_in_the_row_to_that_tab() {
        assert_eq!(Focus::Tab(0).after_showing(2), Some(Focus::Tab(2)));
        assert_eq!(Focus::Group(7).after_showing(2), Some(Focus::Tab(2)));
        assert_eq!(Focus::Address.after_showing(2), None);
        assert_eq!(Focus::Page.after_showing(2), None);
    }

    #[test]
    fn only_the_label_that_folded_its_group_keeps_the_keyboard() {
        let now = Focus::Tab(0);
        assert_eq!(Focus::Group(7).after_folding(7, now), Focus::Group(7));
        assert_eq!(Focus::Group(8).after_folding(7, now), now);
        assert_eq!(Focus::Tab(1).after_folding(7, now), now);
        assert_eq!(Focus::Address.after_folding(7, Focus::Page), Focus::Page);
    }
}
