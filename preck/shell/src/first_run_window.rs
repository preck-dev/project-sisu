// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The program of the first-run screen: a window of its own (rule FL1), with no engine. It ends
//! with the exit code of the mode (`first_run::exit_code`) once the screen is finished and
//! written, and with 0 when the person quits. A screen that asks for the search engine alone
//! ends with `first_run::SEARCH_ONLY_CODE`, also when it is closed. The addresses that later
//! starts bring are printed on standard output when the screen is done, for the program that
//! started this one (rule FR12).

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use accesskit::Action as AccessAction;
use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::keyboard::key::Named;
use iced::widget::operation;
use iced::widget::scrollable::{AbsoluteOffset, RelativeOffset};
use iced::window::{self, Screenshot};
use iced::{Element, Point, Size, Subscription, Task, event, keyboard, system, theme};

use crate::app::reveal::Reveal;
use crate::bridge::{self, FromPlatform};
use crate::cli::Options;
use crate::first_run::{self, Arrow, Due, Key, Outcome, Screen, Stop, View};
use crate::first_run_view::{self, Press};
use crate::paint::Paint;
use crate::settings::tree::Mode;
use crate::settings::window as settings_window;
use crate::{appearance, fonts, look, one_screen, pointer_place, strings};

/// The exit code that the program ends with.
static CODE: AtomicU8 = AtomicU8::new(0);

/// The screen of the folder, held until the program ends (rule FR12).
static CLAIM: OnceLock<one_screen::Claim> = OnceLock::new();

/// The addresses that later starts brought, in the order in which they came (rule FR12).
static KEPT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Where the window hears of those starts.
static CALLS: Mutex<Option<mpsc::UnboundedReceiver<()>>> = Mutex::new(None);

/// The frames that are drawn before each step of a check, so that what the step before changed
/// is on the screen.
const FRAMES_A_STEP: u32 = 8;

#[derive(Clone, Debug)]
enum Message {
    Press(Press),
    Key(Key),
    /// Down (`true`) or Up.
    Arrow(bool),
    /// An arrow or a paging key in a text that scrolls; `None` for Home and End.
    Scroll(Option<f32>, bool),
    PointerDown,
    Opened(window::Id),
    Attached(Result<bool, String>),
    Platform(FromPlatform),
    Dark(theme::Mode),
    /// Only Windows tells us of a contrast theme.
    #[cfg_attr(not(windows), allow(dead_code))]
    Contrast(Option<look::SystemColours>, bool),
    /// Another start asked for the screen.
    Called,
    Frame,
    Screenshot(Screenshot),
    Resized(Size),
    /// The size of the screen that the window is on.
    Monitor(Option<Size>),
}

/// A step of `--check-first-run`, which goes through the screen with the keys.
#[derive(Clone, Copy)]
enum Step {
    Send(Key),
    Picture(&'static str),
}

fn check_steps(due: Due) -> VecDeque<Step> {
    use Key::{Enter, Escape, Next, ShiftTab, Tab};
    use Step::{Picture, Send};
    let mut steps = VecDeque::from([
        Picture("step1"),
        Send(Tab),
        Send(Enter),
        Picture("privacy"),
        Send(Escape),
        Send(Tab),
        Send(Tab),
        Send(Tab),
        Send(Enter),
        Picture("step2"),
        Send(ShiftTab),
        Send(Enter),
        Picture("nothing-chosen"),
        Send(Tab),
        Send(Enter),
        Picture("compare"),
        Send(Escape),
        Send(ShiftTab),
        Send(Next),
        Picture("chosen"),
        Send(ShiftTab),
        Send(Enter),
    ]);
    if due.search {
        steps.extend([
            Picture("search"),
            // "Start browsing" is the last stop: nothing is changed on the way to it.
            Send(ShiftTab),
            Send(Enter),
        ]);
    }
    steps
}

struct FirstRun {
    screen: Screen,
    /// The folder that is written, or none where the run keeps nothing.
    folder: Option<PathBuf>,
    options: Options,
    system: look::System,
    paint: Paint,
    by_keyboard: bool,
    cues: bool,
    window: Option<window::Id>,
    attached: bool,
    check: VecDeque<Step>,
    frames: u32,
    picture: Option<PathBuf>,
    /// The size of the window.
    size: Size,
}

/// Opens the screen and runs until it is finished or closed. The exit code says which.
pub fn run(options: Options, due: Due) -> Result<u8, iced::Error> {
    if let Some(folder) = options.profile.as_deref().filter(|_| !options.no_profile) {
        let address = whole_address(options.address.as_deref());
        let Some(claim) = one_screen::claim(folder, &address) else {
            note!("preck-shell: first-run: the screen is already open for this profile");
            return Ok(0);
        };
        // Nothing else sets it: the program runs one screen.
        let _ = CLAIM.set(claim);
        // From now on, not from when there is a window: no start's address waits for that.
        listen();
    }
    let size = opening_size(&options, due);
    let folder = options.profile.clone().filter(|_| !options.no_profile);
    iced::application(
        move || FirstRun::boot(options.clone(), due),
        FirstRun::update,
        FirstRun::view,
    )
    .title(|_: &FirstRun| first_run::title())
    .subscription(FirstRun::subscription)
    .theme(|app: &FirstRun| app.paint.theme())
    .font(fonts::REGULAR_BYTES)
    .font(fonts::BOLD_BYTES)
    .default_font(fonts::REGULAR)
    .window(window::Settings {
        size,
        // A window that is made for the list is in the middle, so that it is on the screen whole.
        position: if due.search {
            window::Position::Centered
        } else {
            window::Position::Default
        },
        min_size: Some(Size::new(
            size.width.min(look::FIRST_RUN_WIDTH),
            crate::toolbar::MIN_WINDOW.1,
        )),
        visible: !bridge::HIDE_UNTIL_INSTALLED,
        ..window::Settings::default()
    })
    .run()?;
    let code = CODE.load(Ordering::Relaxed);
    // Closed without going on: where only the engine was asked, the default stays in use without
    // being written as a choice, it is not asked again, and the browser opens.
    if code == 0 && !due.legal {
        if let Some(folder) = &folder &&
            let Err(error) = write(folder, None, None)
        {
            note!("preck-shell: first-run: not written: {error}");
        }
        note!("preck-shell: first-run: finished");
        allow_the_next_window_to_the_front();
        give_kept();
        return Ok(first_run::SEARCH_ONLY_CODE);
    }
    // 0: the person quit, and what waited is dropped (rule FN10).
    if code != 0 {
        give_kept();
    }
    Ok(code)
}

/// The size that was asked for; else that of the drawing, or, where the screen has the list of
/// search engines, one in which all of them are seen at once.
fn opening_size(options: &Options, due: Due) -> Size {
    if options.size != Options::default().size {
        Size::new(options.size.0 as f32, options.size.1 as f32)
    } else if due.search {
        Size::new(look::FIRST_RUN_SEARCH_WIDTH, look::FIRST_RUN_SEARCH_HEIGHT)
    } else {
        Size::new(look::FIRST_RUN_WIDTH, look::FIRST_RUN_HEIGHT)
    }
}

/// `size`, made smaller where it does not fit on a screen of the size `monitor` with room left
/// for the title bar and the task bar.
fn fitted(size: Size, monitor: Size) -> Size {
    let room = look::FIRST_RUN_SCREEN_ROOM;
    Size::new(
        size.width.min(monitor.width),
        size.height.min(monitor.height - room),
    )
}

/// Where the window with the corner `corner` goes after it was made smaller, from `old` to `new`,
/// so that its middle stays where it was.
fn recentred(corner: Point, old: Size, new: Size) -> Point {
    Point::new(
        corner.x + (old.width - new.width) / 2.0,
        corner.y + (old.height - new.height) / 2.0,
    )
}

/// The address of a later start as it is sent. A path is read from that program's working
/// directory, so it is made whole there; what is no address is sent as typed, to be refused.
fn whole_address(typed: Option<&str>) -> String {
    let typed = typed.unwrap_or_default();
    crate::address::parse_address(typed).map_or_else(|_| typed.to_owned(), |url| url.to_string())
}

/// Waits for later starts in a thread of its own, which keeps their addresses.
fn listen() {
    let (sender, receiver) = mpsc::unbounded();
    *CALLS.lock().unwrap_or_else(PoisonError::into_inner) = Some(receiver);
    std::thread::spawn(move || {
        while let Some(address) = CLAIM.get().and_then(one_screen::Claim::wait_for_call) {
            first_run::keep(
                &mut KEPT.lock().unwrap_or_else(PoisonError::into_inner),
                address,
            );
            // No window hears it once the screen is done; the address is kept all the same.
            let _ = sender.unbounded_send(());
        }
    });
}

/// Gives the kept addresses to the program that started this one.
fn give_kept() {
    let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if !kept.is_empty() {
        // Nobody reads it where the screen was started by hand.
        let _ = writeln!(std::io::stdout(), "{}", first_run::kept_line(&kept));
    }
}

fn write(folder: &Path, mode: Option<Mode>, engine: Option<&str>) -> std::io::Result<()> {
    let zone = jiff::tz::TimeZone::system();
    let date = jiff::Timestamp::now()
        .to_zoned_datetime(zone)
        .date()
        .to_string();
    first_run::finish(folder, mode, engine, &settings_window::context(), &date)
}

impl FirstRun {
    fn boot(options: Options, due: Due) -> (FirstRun, Task<Message>) {
        let system = look::System {
            dark: false,
            contrast: appearance::contrast(),
        };
        let check = if options.check_first_run {
            check_steps(due)
        } else {
            VecDeque::new()
        };
        let mut app = FirstRun {
            size: opening_size(&options, due),
            screen: Screen::new(due),
            folder: (!options.no_profile)
                .then(|| options.profile.clone())
                .flatten(),
            system,
            paint: Paint::new(look::Colours::new(
                look::Scheme::default(),
                look::Variant::Light,
                &system,
            )),
            by_keyboard: false,
            cues: appearance::keyboard_cues(),
            window: None,
            attached: false,
            check,
            frames: 0,
            picture: None,
            options,
        };
        app.restyle();
        (app, system::theme().map(Message::Dark))
    }

    fn restyle(&mut self) {
        let scheme = self.options.palette.unwrap_or_default();
        let variant = look::variant(self.options.colours, &self.system);
        self.paint = Paint::new(look::Colours::new(scheme, variant, &self.system))
            .with_motion(!appearance::reduced_motion())
            .with_rings(self.by_keyboard || self.cues);
    }

    fn view(&self) -> Element<'_, Message> {
        first_run_view::view(
            self.paint,
            &self.screen,
            first_run::https_only_is_built(),
            self.size.width,
        )
        .map(Message::Press)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        let before = self.screen.clone();
        let task = self.act(message);
        let place = |screen: &Screen| {
            (
                screen.view,
                screen.focus,
                screen.engine,
                screen.open,
                screen.how,
            )
        };
        if place(&self.screen) != place(&before) {
            return Task::batch([task, self.show_focus()]);
        }
        if self.screen != before {
            self.publish();
        }
        task
    }

    /// Scrolls to where the keyboard is, and tells the screen reader.
    fn show_focus(&mut self) -> Task<Message> {
        self.publish();
        let down = match self.screen.focus {
            // The list opens at its top, with the engine that is set in view.
            Stop::Heading if self.screen.view == View::Search => {
                return operation::snap_to(
                    first_run_view::scroll_id(),
                    RelativeOffset {
                        x: None,
                        y: Some(0.0),
                    },
                )
                .chain(reveal(first_run_view::engine_id(self.screen.engine)));
            },
            Stop::Heading | Stop::ShowPrivacy | Stop::Region => 0.0,
            Stop::ShowTerms | Stop::Modes => 0.5,
            Stop::Compare => 1.0,
            // The list is long: the chosen engine is measured, and brought into view.
            Stop::Engines | Stop::Details(_) => {
                let at = match self.screen.focus {
                    Stop::Details(at) => at,
                    _ => self.screen.engine,
                };
                return reveal(first_run_view::engine_id(at));
            },
            Stop::How => return reveal(first_run_view::how_id()),
            // The buttons under the column are always in view.
            Stop::Quit | Stop::Accept | Stop::Back | Stop::Start => return Task::none(),
        };
        operation::snap_to(
            first_run_view::scroll_id(),
            RelativeOffset {
                x: None,
                y: Some(down),
            },
        )
    }

    fn publish(&self) {
        if self.attached &&
            let Some(window) = self.window
        {
            let tree = first_run::tree(&self.screen, first_run::https_only_is_built());
            bridge::publish(window, vec![tree]);
        }
    }

    fn key(&mut self, key: Key) -> Task<Message> {
        self.by_keyboard = true;
        self.restyle();
        let outcome = self.screen.key(key);
        self.end(outcome)
    }

    fn end(&mut self, outcome: Outcome) -> Task<Message> {
        match outcome {
            Outcome::Stay => Task::none(),
            Outcome::Quit => iced::exit(),
            Outcome::Finish(mode) => self.finish(mode),
        }
    }

    fn finish(&mut self, mode: Option<Mode>) -> Task<Message> {
        // A check ends by itself and writes nothing: no start of a person's skips the screen.
        if !self.options.check_first_run &&
            let Some(folder) = &self.folder &&
            let Err(error) = write(folder, mode, self.screen.engine_id())
        {
            note!("preck-shell: first-run: not written: {error}");
            // The screen stays and says so (rule FM10).
            self.screen.line = Some(format!(
                "{}{}",
                strings::first_run::NOT_WRITTEN,
                folder.display()
            ));
            return Task::none();
        }
        note!("preck-shell: first-run: finished");
        let code = mode.map_or(first_run::SEARCH_ONLY_CODE, first_run::exit_code);
        CODE.store(code, Ordering::Relaxed);
        allow_the_next_window_to_the_front();
        iced::exit()
    }

    fn act(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Press(Press::Stop(stop)) => {
                let outcome = self.screen.press(stop);
                self.end(outcome)
            },
            Message::Press(Press::Mode(mode)) => {
                self.screen.press_mode(mode);
                Task::none()
            },
            Message::Press(Press::Engine(engine)) => {
                self.screen.press_engine(engine);
                Task::none()
            },
            Message::Key(key) => self.key(key),
            Message::Arrow(down) => match self.screen.arrow(down) {
                Arrow::Key(key) => self.key(key),
                Arrow::Scroll(lines) => {
                    self.by_keyboard = true;
                    self.restyle();
                    let by = f32::from(lines) * look::TARGET;
                    self.act(Message::Scroll(Some(by), false))
                },
            },
            Message::Scroll(by, to_end) => {
                if !self.screen.pages() {
                    return Task::none();
                }
                match by {
                    Some(y) => operation::scroll_by(
                        first_run_view::scroll_id(),
                        AbsoluteOffset { x: 0.0, y },
                    ),
                    None => operation::snap_to(
                        first_run_view::scroll_id(),
                        RelativeOffset {
                            x: None,
                            y: Some(if to_end { 1.0 } else { 0.0 }),
                        },
                    ),
                }
            },
            Message::PointerDown => {
                self.by_keyboard = false;
                self.restyle();
                Task::none()
            },
            Message::Opened(id) => {
                self.window = Some(id);
                window::run(id, move |window| {
                    let attached = bridge::install(id, window);
                    if let Err(error) = pointer_place::attach(window) {
                        note!("preck-shell: the pointer's place: {error}");
                    }
                    attached
                })
                .map(Message::Attached)
            },
            Message::Attached(result) => {
                self.attached = result.unwrap_or_else(|error| {
                    note!("preck-shell: no screen reader can read the window: {error}");
                    false
                });
                let shown = self.show_focus();
                note!("preck-shell: first-run: the screen is open");
                match self.window {
                    Some(id) => {
                        let fit = if self.options.size == Options::default().size {
                            window::monitor_size(id).map(Message::Monitor)
                        } else {
                            Task::none()
                        };
                        let show = if bridge::HIDE_UNTIL_INSTALLED {
                            Task::batch([
                                window::set_mode(id, window::Mode::Windowed),
                                window::gain_focus(id),
                            ])
                        } else {
                            Task::none()
                        };
                        Task::batch([shown, fit, show])
                    },
                    None => shown,
                }
            },
            Message::Platform(FromPlatform::Activated) => {
                self.publish();
                Task::none()
            },
            Message::Platform(FromPlatform::Action(request)) => {
                let Some(target) = first_run::target_of(&self.screen, request.target_node) else {
                    return Task::none();
                };
                match (request.action, target) {
                    (AccessAction::Click, Press::Stop(stop)) => {
                        let outcome = self.screen.press(stop);
                        self.end(outcome)
                    },
                    (AccessAction::Click, Press::Mode(mode)) => {
                        self.screen.press_mode(mode);
                        Task::none()
                    },
                    (AccessAction::Click, Press::Engine(engine)) => {
                        self.screen.press_engine(engine);
                        Task::none()
                    },
                    (
                        AccessAction::Expand | AccessAction::Collapse,
                        Press::Stop(Stop::Details(engine)),
                    ) => {
                        self.screen.expand(
                            Stop::Details(engine),
                            request.action == AccessAction::Expand,
                        );
                        Task::none()
                    },
                    (AccessAction::Expand | AccessAction::Collapse, Press::Stop(Stop::How)) => {
                        self.screen
                            .expand(Stop::How, request.action == AccessAction::Expand);
                        Task::none()
                    },
                    (AccessAction::Focus, Press::Stop(stop)) => {
                        self.by_keyboard = true;
                        self.restyle();
                        self.screen.focus = stop;
                        Task::none()
                    },
                    // Focus moves to a mode and chooses nothing (rule FK7).
                    (AccessAction::Focus, Press::Mode(_)) => {
                        self.by_keyboard = true;
                        self.restyle();
                        self.screen.focus = Stop::Modes;
                        Task::none()
                    },
                    (AccessAction::Focus, Press::Engine(_)) => {
                        self.by_keyboard = true;
                        self.restyle();
                        self.screen.focus = Stop::Engines;
                        Task::none()
                    },
                    _ => Task::none(),
                }
            },
            Message::Dark(mode) => {
                self.system.dark = mode == theme::Mode::Dark;
                self.restyle();
                Task::none()
            },
            Message::Contrast(contrast, cues) => {
                self.system.contrast = contrast;
                self.cues = cues;
                self.restyle();
                Task::none()
            },
            Message::Called => {
                note!("preck-shell: first-run: another start asked for the screen");
                match self.window {
                    // Where the system does not let a window take the front, it marks it.
                    Some(id) => Task::batch([
                        window::minimize(id, false),
                        window::gain_focus(id),
                        window::request_user_attention(
                            id,
                            Some(window::UserAttention::Informational),
                        ),
                    ]),
                    None => Task::none(),
                }
            },
            Message::Resized(size) => {
                self.size = size;
                // A smaller window may have left the engine that is set below its edge.
                if self.screen.view == View::Search {
                    return self.show_focus();
                }
                Task::none()
            },
            Message::Monitor(monitor) => match (monitor, self.window) {
                (Some(monitor), Some(id)) if fitted(self.size, monitor) != self.size => {
                    let (old, new) = (self.size, fitted(self.size, monitor));
                    // The window with the list was opened in the middle for its full size.
                    let centred = self.screen.due.search;
                    window::resize(id, new).chain(window::position(id).then(move |corner| {
                        match corner {
                            Some(corner) if centred => {
                                window::move_to(id, recentred(corner, old, new))
                            },
                            _ => Task::none(),
                        }
                    }))
                },
                _ => Task::none(),
            },
            Message::Frame => self.check_frame(),
            Message::Screenshot(screenshot) => {
                if let Some(path) = self.picture.take() &&
                    let Err(error) = crate::app::save_screenshot(&path, &screenshot)
                {
                    note!("preck-shell: first-run: {error}");
                    return iced::exit();
                }
                Task::none()
            },
        }
    }

    fn check_frame(&mut self) -> Task<Message> {
        self.frames += 1;
        let Some(id) = self.window else {
            return Task::none();
        };
        if self.frames < FRAMES_A_STEP || self.picture.is_some() {
            return Task::none();
        }
        self.frames = 0;
        match self.check.pop_front() {
            Some(Step::Send(key)) => self.key(key),
            Some(Step::Picture(name)) => {
                let Some(file) = &self.options.screenshot else {
                    return Task::none();
                };
                let stem = file.file_stem().unwrap_or_default().to_string_lossy();
                self.picture = Some(file.with_file_name(format!("{stem}-first-run-{name}.png")));
                window::screenshot(id).map(Message::Screenshot)
            },
            None => Task::none(),
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            event::listen_with(input_of),
            window::open_events().map(Message::Opened),
            window::resize_events().map(|(_, size)| Message::Resized(size)),
            // The screen is the only window of its program.
            Subscription::run(bridge::events).map(|(_, event)| Message::Platform(event)),
            system::theme_changes().map(Message::Dark),
            Subscription::run(calls).map(|()| Message::Called),
        ];
        #[cfg(windows)]
        subscriptions.push(
            Subscription::run(appearance::changes)
                .map(|(contrast, cues, ..)| Message::Contrast(contrast, cues)),
        );
        if self.options.check_first_run {
            subscriptions.push(window::frames().map(|_| Message::Frame));
        }
        Subscription::batch(subscriptions)
    }
}

/// Scrolls as far as it takes for the widget to be in view.
fn reveal(id: iced::advanced::widget::Id) -> Task<Message> {
    iced::advanced::widget::operate(Reveal::new(id.clone(), id, first_run_view::scroll_id()))
}

/// The other starts that ask for the screen, as `listen` hears them.
fn calls() -> impl Stream<Item = ()> {
    iced::stream::channel(1, async |mut output| {
        let receiver = CALLS.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(mut receiver) = receiver else {
            return;
        };
        while receiver.next().await.is_some() {
            if output.send(()).await.is_err() {
                break;
            }
        }
    })
}

/// A key or a press of the pointer. The system's key for closing the window is the system's.
fn input_of(event: iced::Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(named),
            modifiers,
            ..
        }) if !modifiers.control() && !modifiers.alt() && !modifiers.logo() => {
            let line = look::TARGET;
            Some(match named {
                Named::Tab if modifiers.shift() => Message::Key(Key::ShiftTab),
                Named::Tab => Message::Key(Key::Tab),
                Named::Enter => Message::Key(Key::Enter),
                Named::Space => Message::Key(Key::Space),
                Named::Escape => Message::Key(Key::Escape),
                Named::ArrowRight => Message::Key(Key::Next),
                Named::ArrowLeft => Message::Key(Key::Previous),
                Named::ArrowDown => Message::Arrow(true),
                Named::ArrowUp => Message::Arrow(false),
                Named::PageDown => Message::Scroll(Some(line * 8.0), false),
                Named::PageUp => Message::Scroll(Some(-line * 8.0), false),
                Named::Home => Message::Scroll(None, false),
                Named::End => Message::Scroll(None, true),
                _ => return None,
            })
        },
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_)) |
        iced::Event::Touch(iced::touch::Event::FingerPressed { .. }) => Some(Message::PointerDown),
        _ => None,
    }
}

/// On Windows the window that comes to the front next is another program's: this one, which the
/// person has just pressed or started, lets it.
pub fn allow_the_next_window_to_the_front() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        // SAFETY: the call takes a process number and nothing else.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_with_the_list_is_larger_and_fits_a_low_screen() {
        let size = |search| {
            let due = Due {
                legal: true,
                search,
            };
            opening_size(&Options::default(), due)
        };
        assert_eq!(size(false), Size::new(470.0, 560.0));
        assert_eq!(size(true), Size::new(760.0, 800.0));
        let low = fitted(size(true), Size::new(1366.0, 768.0));
        assert_eq!(low, Size::new(760.0, 688.0));
        // Opened in the middle of that screen, its top was above the edge.
        let corner = recentred(Point::new(303.0, -16.0), size(true), low);
        assert_eq!(corner, Point::new(303.0, 40.0));
        assert_eq!(fitted(size(true), Size::new(1920.0, 1080.0)), size(true));
    }
}
