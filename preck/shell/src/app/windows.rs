// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The windows of the program (`docs/design/ux/windows.md`): Iced's daemon, which holds an
//! [`App`] for each window, hands each its messages, opens a window when one asks for it and
//! ends the program when the last one is closed (rules WN1 and WN7).

use iced::advanced::widget::Operation;
use iced::advanced::widget::operation::{Focusable, Outcome, Scrollable, TextInput};
use iced_runtime::{Action, task};

use super::events::subscription;
use super::{moved, *};
use crate::closed_tabs::KEPT_FOR;

mod check;
#[cfg(test)]
mod clear_site_tests;
mod moving;
mod private_check;
mod tabs_check;

/// A message, and whom it is for.
#[derive(Clone, Debug)]
pub(super) enum Routed {
    /// For the window with this id.
    One(window::Id, Message),
    /// For every window: the engine woke the program, or the system changed.
    Every(Message),
    /// The window with this id has been closed.
    Closed(window::Id),
    /// `KEPT_FOR` has passed since the private session with this number ended.
    PrivateTimeUp(u64),
    /// Where each window is, for a tab that was dragged out of the window with this id.
    Dropped {
        from: window::Id,
        request: moved::Request,
        places: Vec<moving::Place>,
    },
    /// The page test of a second window looks again.
    Check,
    /// A picture that the page test asked for.
    Picture(Screenshot),
}

/// The windows that are open.
pub(super) struct Windows {
    open: Vec<(window::Id, App)>,
    /// The windows in the order in which they had the keyboard, the last one on top, as the
    /// system raises a window that gets it. The top one is the first to be told what is for
    /// every window, such as the address that a second start of the program hands over, and a
    /// tab that is let go over several windows goes to the highest of them.
    stack: Vec<window::Id>,
    /// Set once the last window has been closed. It is kept until the program ends, and is
    /// told nothing more.
    ended: bool,
    check: Option<check::Run>,
    /// The page test of the tabs of last time with two windows.
    tabs_check: Option<tabs_check::Run>,
    /// The page test of a private window.
    private_check: Option<private_check::Run>,
}

/// How a window of this `kind` is opened, at the size that `options` give.
fn settings(options: &Options, kind: WindowKind) -> window::Settings {
    let (width, height) = options.size;
    window::Settings {
        size: Size::new(width as f32, height as f32),
        min_size: Some(Size::from(crate::toolbar::MIN_WINDOW)),
        // AccessKit's adapter must be attached before the window is first shown, so on a
        // system that has one the window is opened hidden and shown once it is attached.
        visible: !bridge::HIDE_UNTIL_INSTALLED,
        // The window draws its own title bar unless the system's is asked for.
        decorations: options.system_title_bar || !OWN_TITLE_BAR,
        // The system's own close must ask too, before a private download is cancelled (PV5).
        exit_on_close_request: !kind.is_private(),
        ..window::Settings::default()
    }
}

/// Opens the first window and runs until the last window is closed.
pub(super) fn run(options: Options) -> iced::Result {
    let ran = iced::daemon(
        move || Windows::boot(options.clone()),
        Windows::update,
        Windows::view,
    )
    .title(Windows::title)
    .subscription(subscription)
    .theme(Windows::theme)
    .font(fonts::REGULAR_BYTES)
    .font(fonts::BOLD_BYTES)
    .default_font(fonts::REGULAR)
    .scale_factor(Windows::scale_factor)
    .run();
    // A picture that is still being copied is not lost with the program.
    crate::picture_clipboard::finish();
    ran
}

impl Windows {
    fn boot(mut options: Options) -> (Windows, Task<Routed>) {
        let settings = settings(&options, WindowKind::Ordinary);
        // The pictures of the page test are its own, not those of a run for one picture.
        let check = options
            .check_windows
            .then(|| check::Run::start(options.screenshot.take()));
        let tabs_check = options.check_tabs_windows.and_then(|which| {
            let pictures = options.screenshot.take();
            tabs_check::Run::start(which, &mut options, pictures)
                // The run goes on with no test, and ends at its time limit with an error.
                .inspect_err(|why| note!("preck-shell: the check failed: {why}"))
                .ok()
        });
        let private_check = options
            .check_private
            .clone()
            .map(|which| private_check::Run::start(which, options.screenshot.take()));
        let (mut app, started) = App::boot(options);
        app.takes_keyboard = true;
        if tabs_check.as_ref().is_some_and(tabs_check::Run::is_first) {
            let profile = crate::settings::profile::change(
                &app.context,
                &app.loaded.borrow().profile,
                "startup.open",
                "last_tabs",
            )
            .after;
            app.loaded.borrow_mut().keep(&profile);
        }
        let mut more = std::mem::take(&mut app.more_windows);
        // Without an engine no further window can show anything: the file keeps them.
        if app.engine_failed() {
            more.clear();
        }
        let (id, opened) = window::open(settings);
        app.access.window = Some(id);
        let mut windows = Windows {
            open: vec![(id, app)],
            stack: vec![id],
            ended: false,
            check,
            tabs_check,
            private_check,
        };
        let mut tasks = vec![when_open(id, opened, started)];
        // The other windows of last time (rule WN8), each after the one before it.
        for (saved, unloaded) in more {
            let (app, started) = windows.open[0].1.another_with(saved, unloaded);
            tasks.push(windows.add(app, started));
        }
        (windows, Task::batch(tasks))
    }

    fn at(&self, id: window::Id) -> Option<usize> {
        self.open.iter().position(|(window, _)| *window == id)
    }

    fn app(&self, id: window::Id) -> Option<&App> {
        self.open
            .iter()
            .find_map(|(window, app)| (*window == id).then_some(app))
    }

    pub(super) fn apps(&self) -> impl Iterator<Item = &App> {
        self.open.iter().map(|(_, app)| app)
    }

    /// The window that was opened first of those that are open.
    pub(super) fn first(&self) -> Option<(window::Id, &App)> {
        self.open.first().map(|(window, app)| (*window, app))
    }

    /// Whether a page test of several windows runs.
    pub(super) fn checks(&self) -> bool {
        self.check.is_some() || self.tabs_check.is_some() || self.private_check.is_some()
    }

    /// The window has the keyboard now, and so is on top.
    fn raise(&mut self, id: window::Id) {
        self.stack.retain(|other| *other != id);
        self.stack.push(id);
    }

    fn title(&self, id: window::Id) -> String {
        self.app(id).map(App::title).unwrap_or_default()
    }

    fn theme(&self, id: window::Id) -> Option<iced::Theme> {
        self.app(id).map(|app| app.paint.theme())
    }

    fn scale_factor(&self, id: window::Id) -> f32 {
        self.app(id).map_or(1.0, |app| app.text_scale)
    }

    fn view(&self, id: window::Id) -> Element<'_, Routed> {
        let Some(app) = self.app(id) else {
            return Space::new().into();
        };
        marked(id, app.view().map(move |message| Routed::One(id, message)))
    }

    fn update(&mut self, routed: Routed) -> Task<Routed> {
        if self.ended {
            return Task::none();
        }
        match routed {
            Routed::One(id, message) => self.one(id, message),
            Routed::Every(message) => self.every(&message),
            Routed::Closed(id) => self.closed(id, address::after),
            Routed::PrivateTimeUp(session) => {
                if let Some((_, app)) = self.open.first() {
                    app.program.private_time_is_up(session);
                }
                Task::none()
            },
            Routed::Dropped {
                from,
                request,
                places,
            } => self.dropped(from, request, &places),
            Routed::Check if self.tabs_check.is_some() => self.tabs_check_step(),
            Routed::Check if self.private_check.is_some() => self.private_check_step(),
            Routed::Check => self.check_step(),
            Routed::Picture(picture) if self.tabs_check.is_some() => {
                self.tabs_check_picture(&picture)
            },
            Routed::Picture(picture) if self.private_check.is_some() => {
                self.private_check_picture(&picture)
            },
            Routed::Picture(picture) => self.check_picture(&picture),
        }
    }

    fn one(&mut self, id: window::Id, message: Message) -> Task<Routed> {
        let Some(at) = self.at(id) else {
            return Task::none();
        };
        if matches!(message, Message::WindowFocused) {
            self.raise(id);
        }
        // The pointer moves often, and nothing that other windows see follows from it: at
        // most, what is dragged along this window's row moves.
        if matches!(message, Message::PointerAt(_)) {
            return scoped(id, self.open[at].1.update(message));
        }
        self.tell_of_others(at);
        let task = scoped(id, self.open[at].1.update(message));
        let others = self.follow(Some(id));
        self.reload_cleared();
        Task::batch([task, others, self.open_asked(), self.move_asked()])
    }

    /// Has the other windows of a window's kind load the pages again of a site whose data it
    /// cleared (rules SD5 and SD7).
    fn reload_cleared(&mut self) {
        let Some((id, private, site)) = self
            .open
            .iter_mut()
            .find_map(|(id, app)| Some((*id, app.kind.is_private(), app.cleared_site.take()?)))
        else {
            return;
        };
        for (other, app) in &self.open {
            if *other != id && app.kind.is_private() == private {
                app.reload_cleared(&site);
            }
        }
    }

    /// Hands a message to every window, the front one first.
    fn every(&mut self, message: &Message) -> Task<Routed> {
        let front = self.stack.last().copied();
        let mut ids: Vec<window::Id> = self.open.iter().map(|(id, _)| *id).collect();
        ids.sort_by_key(|id| Some(*id) != front);
        let mut tasks = Vec::new();
        for id in ids {
            if let Some(at) = self.at(id) {
                self.tell_of_others(at);
                tasks.push(scoped(id, self.open[at].1.update(message.clone())));
            }
        }
        tasks.push(self.follow(None));
        tasks.push(self.open_asked());
        tasks.push(self.move_asked());
        Task::batch(tasks)
    }

    /// Has the windows other than `but` see what has changed in what they all share.
    fn follow(&mut self, but: Option<window::Id>) -> Task<Routed> {
        if self.open.len() < 2 {
            return Task::none();
        }
        Task::batch(
            self.open
                .iter_mut()
                .filter(|(id, _)| Some(*id) != but)
                .map(|(id, app)| scoped(*id, app.follow_other_window()))
                .collect::<Vec<_>>(),
        )
    }

    /// Opens the window that a command "New window" or "New private window" asked for (rules
    /// WN1 and WN9).
    fn open_asked(&mut self) -> Task<Routed> {
        let Some((at, kind)) = self
            .open
            .iter()
            .enumerate()
            .find_map(|(at, (_, app))| Some((at, app.wants_window?)))
        else {
            return Task::none();
        };
        // One window, also when several windows heard what asked for it.
        let address = self.open[at].1.wants_address.take();
        for (_, app) in &mut self.open {
            app.wants_window = None;
            app.wants_address = None;
        }
        let asking = &mut self.open[at].1;
        let (app, started) = match address {
            Some(url) => asking.another_at(url, kind),
            None => asking.another(kind),
        };
        self.add(app, started)
    }

    /// Opens a window for `app`, which then does what it `started` with.
    fn add(&mut self, mut app: App, started: Task<Message>) -> Task<Routed> {
        let (id, opened) = window::open(settings(&app.options, app.kind));
        app.access.window = Some(id);
        self.open.push((id, app));
        self.raise(id);
        when_open(id, opened, started)
    }

    /// A window has been closed, with its tabs (rule WN7). The program ends with the last.
    /// `after` is the timer ([`address::after`]; a test has one that does not wait).
    fn closed<F>(&mut self, id: window::Id, after: impl FnOnce(Duration) -> F) -> Task<Routed>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let Some(at) = self.at(id) else {
            // A window that its last tab has left was taken out before it was closed.
            bridge::remove(id);
            frame::remove(id);
            return Task::none();
        };
        if self.open.len() == 1 {
            self.ended = true;
            return exit();
        }
        let was_private = self.take_out(at).is_private();
        bridge::remove(id);
        frame::remove(id);
        // The choices for blocking of the session that ended stay for late requests, but not
        // for ever (rule PV4).
        let program = &self.open[0].1.program;
        let timer = if was_private && program.private_windows() == 0 {
            let session = program.private_session();
            Task::perform(after(KEPT_FOR), move |()| Routed::PrivateTimeUp(session))
        } else {
            Task::none()
        };
        Task::batch([self.follow(None), timer])
    }

    /// Takes the window in this place out of the list, with its tabs, and says of what kind it
    /// was. Not the only one.
    fn take_out(&mut self, at: usize) -> WindowKind {
        let (id, mut gone) = self.open.remove(at);
        gone.put_tabs_away();
        let kind = gone.kind;
        drop(gone);
        self.stack.retain(|other| *other != id);
        kind
    }
}

/// What is done once the window `id` is open: it is told so, and then what it started with,
/// which needs the window's widgets, is done.
fn when_open(id: window::Id, opened: Task<window::Id>, started: Task<Message>) -> Task<Routed> {
    opened
        .then(move |_| Task::done(Routed::One(id, Message::Opened(id))))
        .chain(scoped(id, started))
}

/// The id of the outer container of every window, which tells an operation that the widgets of
/// another window begin.
const WINDOW_ID: &str = "window";

/// What the window `id` draws, in the containers that say whose the widgets are (`Scoped`).
pub(super) fn marked<'a, M: 'a>(id: window::Id, content: Element<'a, M>) -> Element<'a, M> {
    let own = container(content).id(mark(id)).width(Fill).height(Fill);
    container(own).id(WINDOW_ID).width(Fill).height(Fill).into()
}

/// The id of the container that holds all that the window `id` draws.
pub(super) fn mark(id: window::Id) -> widget::Id {
    widget::Id::from(format!("window-{id:?}"))
}

/// The task of one window as the program's: its messages come back to that window, and what it
/// does to widgets is done to that window's alone. Iced runs an operation on the widgets of
/// every window, and the windows' widgets have the same ids.
fn scoped(id: window::Id, task: Task<Message>) -> Task<Routed> {
    let Some(stream) = task::into_stream(task) else {
        return Task::none();
    };
    // Every other action is passed on as it came. Iced has no call that does this.
    Task::stream(stream).then(move |action: Action<Message>| match action {
        Action::Output(message) => Task::done(Routed::One(id, message)),
        Action::Widget(operation) => {
            task::effect(Action::Widget(Box::new(Scoped::new(mark(id), operation))))
        },
        Action::LoadFont { bytes, channel } => task::effect(Action::LoadFont { bytes, channel }),
        Action::Clipboard(action) => task::effect(Action::Clipboard(action)),
        Action::Window(action) => task::effect(Action::Window(action)),
        Action::System(action) => task::effect(Action::System(action)),
        Action::Image(action) => task::effect(Action::Image(action)),
        Action::Reload => task::effect(Action::Reload),
        Action::Exit => task::effect(Action::Exit),
    })
}

/// An operation on widgets that sees those of the window whose container has the id `mark`, and
/// no others. Iced goes through one window after the other: its tree, and then what hangs over
/// it (the menu of a row, `popup.rs`), which is in no container of the tree. So what follows a
/// window's mark is that window's, up to the next window.
pub(super) struct Scoped<T> {
    mark: widget::Id,
    operation: Box<dyn Operation<T>>,
    /// Whether the next container is the one with a window's mark.
    marker: bool,
    mine: bool,
}

impl<T> Scoped<T> {
    pub(super) fn new(mark: widget::Id, operation: Box<dyn Operation<T>>) -> Scoped<T> {
        Scoped {
            mark,
            operation,
            marker: false,
            mine: false,
        }
    }
}

impl<T: 'static> Operation<T> for Scoped<T> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle) {
        if std::mem::take(&mut self.marker) {
            self.mine = id == Some(&self.mark);
        } else if id == Some(&widget::Id::new(WINDOW_ID)) {
            self.marker = true;
        } else if self.mine {
            self.operation.container(id, bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: iced::Vector,
        state: &mut dyn Scrollable,
    ) {
        if self.mine {
            self.operation
                .scrollable(id, bounds, content_bounds, translation, state);
        }
    }

    fn focusable(&mut self, id: Option<&widget::Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if self.mine {
            self.operation.focusable(id, bounds, state);
        }
    }

    fn text_input(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        state: &mut dyn TextInput,
    ) {
        if self.mine {
            self.operation.text_input(id, bounds, state);
        }
    }

    fn text(&mut self, id: Option<&widget::Id>, bounds: Rectangle, text: &str) {
        if self.mine {
            self.operation.text(id, bounds, text);
        }
    }

    fn custom(&mut self, id: Option<&widget::Id>, bounds: Rectangle, state: &mut dyn Any) {
        if self.mine {
            self.operation.custom(id, bounds, state);
        }
    }

    fn finish(&self) -> Outcome<T> {
        match self.operation.finish() {
            Outcome::Chain(next) => Outcome::Chain(Box::new(Scoped::new(self.mark.clone(), next))),
            done => done,
        }
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::widget::Tree;
    use iced::advanced::widget::operation::focusable;
    use iced::advanced::{Layout, layout};
    use iced::futures::FutureExt;
    use iced::widget::{column, text_input};

    use super::*;
    use crate::switch::Blocker as SwitchBlocker;

    type FieldState =
        text_input::State<<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>;

    /// Two windows have a field with the same id. What is done to one window's leaves the
    /// other's as it was.
    #[test]
    fn an_operation_of_one_window_leaves_the_other_alone() {
        let renderer = crate::drawing::processor_renderer(iced::Font::DEFAULT, iced::Pixels(16.0));
        let size = Size::new(600.0, 500.0);
        let limits = layout::Limits::new(Size::ZERO, size);
        let ids = [window::Id::unique(), window::Id::unique()];
        // One operation goes through all windows, one after the other, as Iced runs it.
        let mut operation = Scoped::new(
            mark(ids[0]),
            Box::new(focusable::focus::<()>(widget::Id::new("field"))),
        );
        let focused = ids.map(|window| {
            let mut view: Element<'_, ()> =
                marked(window, column![text_input("", "").id("field")].into());
            let mut tree = Tree::new(&view);
            let node = view.as_widget_mut().layout(&mut tree, &renderer, &limits);
            view.as_widget_mut()
                .operate(&mut tree, Layout::new(&node), &renderer, &mut operation);
            // A container has the tree of what it holds: here the column's.
            tree.children[0]
                .state
                .downcast_ref::<FieldState>()
                .is_focused()
        });
        assert_eq!(focused, [true, false]);
    }

    /// The system's close of a private window is heard, so that it can ask (rule PV5); that of
    /// an ordinary one closes it.
    #[test]
    fn a_private_window_does_not_close_by_itself() {
        let options = Options::default();
        assert!(settings(&options, WindowKind::Ordinary).exit_on_close_request);
        assert!(!settings(&options, WindowKind::Private).exit_on_close_request);
    }

    /// When two windows have asked for a window, one is opened, and the address that the other
    /// asked for is not kept for its next one.
    #[test]
    fn a_window_that_was_not_opened_leaves_no_address_behind() {
        let folder = tempfile::tempdir().expect("a folder");
        let options = Options {
            profile: Some(folder.path().to_owned()),
            ..Options::default()
        };
        let system = look::System {
            dark: false,
            contrast: None,
        };
        let (mut first, _) = App::without_engine(options.clone(), system);
        let mut second =
            App::window_as(first.program.clone(), options, system, WindowKind::Ordinary);
        first.wants_window = Some(WindowKind::Ordinary);
        second.wants_window = Some(WindowKind::Private);
        second.wants_address = url::Url::parse("https://example.org/").ok();
        let mut windows = Windows {
            open: vec![
                (window::Id::unique(), first),
                (window::Id::unique(), second),
            ],
            stack: Vec::new(),
            ended: false,
            check: None,
            tabs_check: None,
            private_check: None,
        };
        let _ = windows.open_asked();
        assert!(
            windows
                .open
                .iter()
                .all(|(_, app)| app.wants_address.is_none())
        );
    }

    /// What private windows chose for blocking is kept for `KEPT_FOR` after the last one has
    /// closed, for late requests, and no longer (rule PV4). The timer of an earlier session
    /// does nothing to a later one.
    #[test]
    fn the_private_choices_for_blocking_are_forgotten_after_a_time() {
        const PAGE: &str = "https://example.org/a";
        let folder = tempfile::tempdir().expect("a folder");
        let options = Options {
            profile: Some(folder.path().to_owned()),
            ..Options::default()
        };
        let system = look::System {
            dark: false,
            contrast: None,
        };
        let (mut ordinary, _) = App::without_engine(options, system);
        ordinary.site.set_blocker(SwitchBlocker::On);
        let program = ordinary.program.clone();
        // What the blocker of private pages asks.
        let asked = ordinary.site.shared();
        let mut windows = Windows {
            open: vec![(window::Id::unique(), ordinary)],
            stack: Vec::new(),
            ended: false,
            check: None,
            tabs_check: None,
            private_check: None,
        };
        // A private window in which blocking is turned off for the site.
        let open = |windows: &mut Windows| {
            let mut app = App::window_as(
                program.clone(),
                Options::default(),
                system,
                WindowKind::Private,
            );
            if !asked.is_off_for_private(PAGE) {
                let _ = app.site.turn(PAGE);
            }
            let id = window::Id::unique();
            windows.open.push((id, app));
            id
        };
        // Closes a window: how long the timers that were started are for, and their messages.
        let close = |windows: &mut Windows, id| {
            let mut waits = Vec::new();
            let task = windows.closed(id, |delay| {
                waits.push(delay);
                std::future::ready(())
            });
            let mut due = Vec::new();
            if let Some(mut stream) = task::into_stream(task) {
                // A task of Iced's gives way once before its first message, so it is asked
                // more than once. What the other windows do may never end: hence the limit.
                for _ in 0..1000 {
                    match stream.next().now_or_never() {
                        Some(Some(Action::Output(message @ Routed::PrivateTimeUp(_)))) => {
                            due.push(message);
                        },
                        Some(None) => break,
                        _ => {},
                    }
                }
            }
            (waits, due)
        };

        let first = open(&mut windows);
        let second = open(&mut windows);
        let (waits, _) = close(&mut windows, first);
        assert!(waits.is_empty(), "a private window is still open");
        let (waits, mut due) = close(&mut windows, second);
        assert_eq!(waits, [KEPT_FOR]);
        assert!(asked.is_off_for_private(PAGE), "kept before the limit");
        let _ = windows.update(due.remove(0));
        assert!(!asked.is_off_for_private(PAGE), "gone after the limit");

        let third = open(&mut windows);
        let (_, mut old) = close(&mut windows, third);
        let fourth = open(&mut windows);
        let _ = windows.update(old.remove(0));
        assert!(asked.is_off_for_private(PAGE), "the session that runs");
        // Also once that session has ended, its own time counts.
        let third = open(&mut windows);
        let _ = close(&mut windows, fourth);
        let (_, mut due) = close(&mut windows, third);
        let next = open(&mut windows);
        let (_, mut later) = close(&mut windows, next);
        let _ = windows.update(due.remove(0));
        assert!(
            asked.is_off_for_private(PAGE),
            "a timer of an earlier session"
        );
        let _ = windows.update(later.remove(0));
        assert!(!asked.is_off_for_private(PAGE));
    }

    /// The window whose tabs were written last is closed: those of the window that is left are
    /// written at once, without a message to it.
    #[test]
    fn closing_a_window_writes_the_tabs_of_the_one_left() {
        let folder = tempfile::tempdir().expect("a folder");
        let options = Options {
            profile: Some(folder.path().to_owned()),
            ..Options::default()
        };
        let system = look::System {
            dark: false,
            contrast: None,
        };
        let (mut left, _) = App::without_engine(options, system);
        let mut closed = App::window(left.program.clone(), Options::default(), system);
        let change = crate::settings::profile::change(
            &left.context,
            &left.loaded.borrow().profile,
            "startup.open",
            "last_tabs",
        );
        left.apply_profile(&change.after);
        for (app, address) in [
            (&mut left, "https://left.example/"),
            (&mut closed, "https://closed.example/"),
        ] {
            let tab = app.tabs.active_mut();
            tab.content = Content::Web;
            tab.page.url = Some(address.to_owned());
            app.remember_tabs();
        }
        let ids = [window::Id::unique(), window::Id::unique()];
        let mut windows = Windows {
            open: vec![(ids[0], left), (ids[1], closed)],
            stack: vec![ids[1]],
            ended: false,
            check: None,
            tabs_check: None,
            private_check: None,
        };
        let written = || {
            let store = crate::settings::store::Store::new(folder.path());
            format!("{:?}", store.last_tabs())
        };
        assert!(written().contains("closed.example"), "{}", written());

        let _ = windows.closed(ids[1], address::after);
        assert!(written().contains("left.example"), "{}", written());
        assert!(!written().contains("closed.example"), "{}", written());
    }
}
