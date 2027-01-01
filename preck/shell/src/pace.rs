// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The one clock of the pictures (issue #1224): the screen's next picture starts the engine's,
//! and the input that arrives between two pictures is taken together.
//!
//! The engine asks to be told when its next picture is to begin ([`Clock::next_picture`], behind
//! Servo's `RefreshDriver`). A thread of its own then waits for the screen ([`Screen`]) and tells
//! it. With nothing asked, the thread sleeps: a page that stands still costs nothing. While the
//! window is minimised, what was asked is held back, so that nothing is drawn.
//!
//! Nothing here needs a window or the engine; what asks the system about the screen is
//! `screen.rs`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// Pictures a second where the system does not say what the screen shows: what the engine's own
/// timer does.
pub const UNKNOWN_RATE: f64 = 120.0;

/// How often a minimised window is looked at again, while something waits for it to be shown.
const HIDDEN_LOOK: Duration = Duration::from_millis(100);

/// What the clock asks of the screen that the window is on. Its calls come from the clock's
/// thread, and `rate` and `hidden` from the window's too.
pub trait Screen: Send + Sync {
    /// The pictures a second of the screen that the window is on now, if the system says.
    fn rate(&self) -> Option<f64>;

    /// Whether the window is minimised or hidden.
    fn hidden(&self) -> bool {
        false
    }

    /// Waits for the screen's next picture. `false` where that cannot be done; the clock then
    /// keeps the time itself.
    fn wait(&self) -> bool {
        false
    }
}

/// The screen of each window, by the window's handle, for [`take_picture`]. It is asked each
/// time: the clock hears a rate only once a page asks for a picture, and a window draws before
/// that. The window's clock owns the screen, so that a closed window's goes with it.
static HELD_TO: Mutex<Vec<(isize, Weak<dyn Screen>)>> = Mutex::new(Vec::new());

/// The window that drew last and when its next picture is due, for [`would_leave_out`].
#[cfg(feature = "window")]
static DUE: Mutex<(isize, Option<Instant>)> = Mutex::new((0, None));

/// The longest that the window's thread rests over a picture that is left out.
#[cfg(feature = "window")]
const REST: Duration = Duration::from_millis(2);

/// How often a redraw is asked for, at most, before it is given up: a window that is minimised or
/// closed shows no picture.
const REDRAW_ASKS: u32 = 10;

/// The redraws that windows are owed after a picture was left out. One that is asked for may get
/// lost (Windows drops it while the window is at its drawing), so it stays owed until the window
/// shows a picture.
#[cfg_attr(not(all(windows, feature = "window")), allow(dead_code))]
pub(crate) struct Redraws(Vec<Owed>);

struct Owed {
    window: isize,
    at: Instant,
    /// How long after one ask the next one comes: a picture of the window's screen.
    again: Duration,
    asks: u32,
}

#[cfg_attr(not(all(windows, feature = "window")), allow(dead_code))]
impl Redraws {
    pub(crate) const fn new() -> Self {
        Redraws(Vec::new())
    }

    /// `window` is to draw at `at`, whatever it was owed before, and is asked again each
    /// `again` after that until it shows a picture.
    pub(crate) fn owe(&mut self, window: isize, at: Instant, again: Duration) {
        self.shown(window);
        self.0.push(Owed {
            window,
            at,
            again,
            asks: REDRAW_ASKS,
        });
    }

    /// `window` has shown a picture: it is owed nothing.
    pub(crate) fn shown(&mut self, window: isize) {
        self.0.retain(|owed| owed.window != window);
    }

    /// The windows to ask for a redraw at `now`. Each is asked again after its `again`, unless
    /// it shows a picture before that.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<isize> {
        let mut due = Vec::new();
        self.0.retain_mut(|owed| {
            if owed.at > now {
                return true;
            }
            due.push(owed.window);
            owed.at = now + owed.again;
            owed.asks -= 1;
            owed.asks > 0
        });
        due
    }

    /// When the next redraw is to be asked for.
    pub(crate) fn next(&self) -> Option<Instant> {
        self.0.iter().map(|owed| owed.at).min()
    }
}

/// The pictures of pages that were taken, of all windows, and what each window has shown of
/// them. The program has one, [`PAGES`], and its tests share it. A test that counts pictures or
/// waits makes its own, since other tests run the engine, which takes pictures of pages.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
struct Pages {
    /// How many pictures were taken.
    taken: u64,
    /// When the last one was taken.
    last: Option<Instant>,
    /// `taken` as it was when each window last showed a picture.
    shown: Vec<(isize, u64)>,
}

static PAGES: Mutex<Pages> = Mutex::new(Pages::new());

fn pages() -> MutexGuard<'static, Pages> {
    PAGES.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg_attr(not(feature = "window"), allow(dead_code))]
impl Pages {
    const fn new() -> Self {
        Pages {
            taken: 0,
            last: None,
            shown: Vec::new(),
        }
    }

    /// A picture of a page was taken at `now`.
    fn take(&mut self, now: Instant) {
        self.taken += 1;
        self.last = Some(now);
    }

    /// Whether a picture of a page was taken since `window` last showed one. With `shown`, the
    /// window shows it now. One of another window's page counts too, which costs only the
    /// chance to hand one picture over early.
    #[cfg(feature = "window")]
    fn new_page(&mut self, window: isize, shown: bool) -> bool {
        let at = self.shown.iter().position(|(other, _)| *other == window);
        let new = at.map_or(0, |at| self.shown[at].1) != self.taken;
        if shown {
            match at {
                Some(at) => self.shown[at].1 = self.taken,
                None => self.shown.push((window, self.taken)),
            }
        }
        new
    }

    /// [`window_wait`] for the picture of `window` that is ready at `now`. With no wait, the
    /// window shows it.
    #[cfg(feature = "window")]
    fn picture_wait(&mut self, due: &mut Option<Instant>, window: isize, now: Instant) -> Duration {
        let new_page = self.new_page(window, false);
        let wait = window_wait(due, window, now, new_page, self.last);
        if wait.is_zero() {
            self.new_page(window, true);
        }
        wait
    }
}

/// A picture of a page was taken: the window has something new to show.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
pub(crate) fn page_picture_taken() {
    pages().take(Instant::now());
}

/// Whether a window's picture that is ready now is to be shown, where showing one does not wait
/// for the screen (issue #2152): no more are handed over than the screen shows. One that is too
/// early is left out, and the window is asked to draw again when it is due. Waiting here for that
/// long would hold up the input and the pictures behind it. `due` is the window's own.
#[cfg(feature = "window")]
pub fn take_picture(due: &mut Option<Instant>, window: isize) -> bool {
    let now = Instant::now();
    let wait = pages().picture_wait(due, window, now);
    if let Ok(mut last) = DUE.lock() {
        *last = (window, *due);
    }
    if wait.is_zero() {
        crate::screen::shown(window);
        return true;
    }
    // A moment's rest, so that a window that asks for picture after picture does not spin.
    std::thread::sleep(wait.min(REST));
    // Counted from before the rest, which is a part of the wait.
    crate::screen::draw_again(window, now + wait, period(held_to_rate(window)));
    false
}

/// Whether a picture that is drawn now will be left out, so that the report of `--check-smooth`
/// does not count it.
#[cfg(feature = "window")]
pub(crate) fn would_leave_out() -> bool {
    let Ok((window, mut due)) = DUE.lock().map(|last| *last) else {
        return false;
    };
    // Without being counted as shown: this only asks.
    let mut pages = pages();
    let new_page = pages.new_page(window, false);
    !window_wait(&mut due, window, Instant::now(), new_page, pages.last).is_zero()
}

/// How long the picture of `window` that is ready at `now` is held back: nothing if it may be
/// shown, and is then counted in `due`.
///
/// While a page moves, one with nothing new of a page waits for the page's next picture, which
/// shows what the window has changed too (issue #2357). Shown between two of the page's, it
/// would reach the screen by itself at times, as a picture in which nothing moved. A page moves
/// as long as its last picture, taken at `taken`, is no older than a picture and a half.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
fn window_wait(
    due: &mut Option<Instant>,
    window: isize,
    now: Instant,
    new_page: bool,
    taken: Option<Instant>,
) -> Duration {
    if !new_page && let Some(taken) = taken {
        let next = taken + period(held_to_rate(window)) * 3 / 2;
        if next > now {
            return next - now;
        }
    }
    held_window(due, window, now, new_page)
}

/// The pictures of `window` are held to the rate of `screen` from now on: the window's own,
/// which follows it to another screen. The caller keeps `screen` as long as the window draws.
pub fn hold_to(window: isize, screen: Arc<dyn Screen>) {
    let mut held = HELD_TO.lock().unwrap_or_else(PoisonError::into_inner);
    held.retain(|(other, screen)| *other != window && screen.strong_count() > 0);
    held.push((window, Arc::downgrade(&screen)));
}

/// The rate of the screen that was given to [`hold_to`] for `window`. Where the system does not
/// say one, the usual screen's: too few pictures are better than more than the screen shows.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
fn held_to_rate(window: isize) -> Option<f64> {
    let screen = HELD_TO
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(other, _)| *other == window)
        .and_then(|(_, screen)| screen.upgrade());
    screen.and_then(|screen| screen.rate()).or(Some(60.0))
}

/// [`held_back`] at the rate of the screen of `window`.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
fn held_window(due: &mut Option<Instant>, window: isize, now: Instant, new_page: bool) -> Duration {
    held_back(due, now, held_to_rate(window), new_page)
}

/// How long it is until a picture that is ready at `now` may be shown on a screen of `rate`
/// pictures a second; nothing if it may be shown, and is then counted in `due`. One may come a
/// whole picture early, and one with a new picture of the page (`new_page`) two: after an input
/// the window draws the page as it was, and may do so twice, before the engine's picture is
/// there, which is not to wait behind those (issues #2152 and #2540). Over any longer time
/// there is one a picture.
#[cfg_attr(not(feature = "window"), allow(dead_code))]
fn held_back(
    due: &mut Option<Instant>,
    now: Instant,
    rate: Option<f64>,
    new_page: bool,
) -> Duration {
    // A little more often than the rate says: the system gives 59.94 as 59, and a picture that
    // is held back for longer than the screen takes would be late.
    let period = period(rate).mul_f64(0.98);
    let at = due.map_or(now, |due| due.max(now));
    let early = if new_page { period * 2 } else { period };
    let wait = at.saturating_duration_since(now).saturating_sub(early);
    if wait.is_zero() {
        *due = Some(at + period);
    }
    wait
}

/// What the pictures are timed by, for the report of `--check-smooth`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timing {
    /// The screen's pictures a second, if the system says.
    pub rate: Option<f64>,
    /// Whether the last picture was started by the screen itself, and not by a timer.
    pub by_the_screen: bool,
}

type Callback = Box<dyn Fn() + Send>;

struct State {
    asked: Vec<Callback>,
    screen: Option<Arc<dyn Screen>>,
    by_the_screen: bool,
    last: Option<Instant>,
    over: bool,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    ticks: AtomicU64,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        // Nothing is left half done by a panic: a callback is called without the lock.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Ends the thread when the last [`Clock`] goes.
struct Owner(Arc<Shared>);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.state().over = true;
        self.0.changed.notify_all();
    }
}

/// The clock. Copies are the same clock.
#[derive(Clone)]
pub struct Clock(Arc<Owner>);

impl Default for Clock {
    fn default() -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                asked: Vec::new(),
                screen: None,
                by_the_screen: false,
                last: None,
                over: false,
            }),
            changed: Condvar::new(),
            ticks: AtomicU64::new(0),
        });
        let run = shared.clone();
        std::thread::Builder::new()
            .name("PictureClock".to_owned())
            .spawn(move || run_clock(&run))
            .expect("the thread of the picture clock");
        Clock(Arc::new(Owner(shared)))
    }
}

impl Clock {
    fn shared(&self) -> &Shared {
        &self.0.0
    }

    /// The window is on this screen from now on.
    pub fn set_screen(&self, screen: Arc<dyn Screen>) {
        self.shared().state().screen = Some(screen);
    }

    /// Calls `begin` when the next picture is to begin. Every call asked for is made, once.
    pub fn next_picture(&self, begin: impl Fn() + Send + 'static) {
        self.shared().state().asked.push(Box::new(begin));
        self.shared().changed.notify_all();
    }

    /// How many pictures the clock has started.
    pub fn ticks(&self) -> u64 {
        self.shared().ticks.load(Ordering::SeqCst)
    }

    /// How long ago the last picture was started.
    pub fn since_last(&self) -> Option<Duration> {
        self.shared().state().last.map(|last| last.elapsed())
    }

    /// Whether the window is minimised or hidden.
    pub fn hidden(&self) -> bool {
        let screen = self.shared().state().screen.clone();
        screen.is_some_and(|screen| screen.hidden())
    }

    pub fn timing(&self) -> Timing {
        let (screen, by_the_screen) = {
            let state = self.shared().state();
            (state.screen.clone(), state.by_the_screen)
        };
        Timing {
            rate: screen.and_then(|screen| screen.rate()),
            by_the_screen,
        }
    }
}

/// The time between two pictures at `rate` pictures a second.
pub fn period(rate: Option<f64>) -> Duration {
    let rate = rate
        .filter(|rate| rate.is_finite() && *rate >= 1.0)
        .unwrap_or(UNKNOWN_RATE);
    Duration::from_secs_f64(1.0 / rate)
}

/// The first time after `now` that is a whole number of periods after `anchor`, so that a timer
/// does not drift by what each picture's work takes.
pub fn next_on_grid(anchor: Instant, period: Duration, now: Instant) -> Instant {
    let gone = now.saturating_duration_since(anchor).as_nanos();
    let into = gone % period.as_nanos().max(1);
    now + period.saturating_sub(Duration::from_nanos(into as u64))
}

fn run_clock(shared: &Shared) {
    let anchor = Instant::now();
    loop {
        let screen = {
            let mut state = shared.state();
            while state.asked.is_empty() && !state.over {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if state.over {
                return;
            }
            state.screen.clone()
        };
        if screen.as_ref().is_some_and(|screen| screen.hidden()) {
            std::thread::sleep(HIDDEN_LOOK);
            continue;
        }
        let period = period(screen.as_ref().and_then(|screen| screen.rate()));
        let by_the_screen = screen.as_ref().is_some_and(|screen| screen.wait());
        if by_the_screen {
            // A screen that is off, or a remote desktop, may answer at once: not more often than
            // twice its rate.
            let last = shared.state().last;
            if let Some(last) = last {
                std::thread::sleep((period / 2).saturating_sub(last.elapsed()));
            }
        } else {
            let now = Instant::now();
            std::thread::sleep(next_on_grid(anchor, period, now).saturating_duration_since(now));
        }
        let asked = {
            let mut state = shared.state();
            state.by_the_screen = by_the_screen;
            state.last = Some(Instant::now());
            std::mem::take(&mut state.asked)
        };
        shared.ticks.fetch_add(1, Ordering::SeqCst);
        for begin in asked {
            begin();
        }
    }
}

/// An input for the page that may wait for the next picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// The pointer is at `x`, `y`.
    Moved { x: f32, y: f32 },
    /// The wheel turned by `dx`, `dy` (whole lines, or else pixels) with the pointer at `x`, `y`.
    Wheel {
        lines: bool,
        dx: f32,
        dy: f32,
        x: f32,
        y: f32,
    },
}

/// Takes together the input that arrives between two pictures. The first of a picture goes to the
/// page at once, so that nothing waits that need not; what follows it before the next picture is
/// kept: the newest place of the pointer, and the sum of the wheel's turns.
#[derive(Debug, Default)]
pub struct Gather {
    /// The picture's number in which the page was last given input, while that picture lasts.
    given_in: Option<u64>,
    kept: Vec<Input>,
}

impl Gather {
    /// `input` arrived in picture number `picture`. Returns what the page is given now.
    pub fn arrived(&mut self, input: Input, picture: u64) -> Vec<Input> {
        if self.given_in.is_none() {
            self.given_in = Some(picture);
            return vec![input];
        }
        self.keep(input);
        self.due(picture)
    }

    fn keep(&mut self, mut input: Input) {
        let same = self.kept.iter().position(|kept| match (kept, &input) {
            (Input::Moved { .. }, Input::Moved { .. }) => true,
            (Input::Wheel { lines: kept, .. }, Input::Wheel { lines, .. }) => kept == lines,
            _ => false,
        });
        if let Some(at) = same &&
            let Input::Wheel { dx, dy, .. } = self.kept.remove(at) &&
            let Input::Wheel { dx: x, dy: y, .. } = &mut input
        {
            *x += dx;
            *y += dy;
        }
        self.kept.push(input);
    }

    /// What the page is given now that the clock is at `picture`.
    pub fn due(&mut self, picture: u64) -> Vec<Input> {
        match self.given_in {
            Some(given) if picture > given => {
                // What was kept is this picture's input; with none, the next one goes at once.
                self.given_in = (!self.kept.is_empty()).then_some(picture);
                std::mem::take(&mut self.kept)
            },
            _ => Vec::new(),
        }
    }

    /// Everything that waits, for what must not overtake it (a button, a key, another tab).
    pub fn all(&mut self) -> Vec<Input> {
        std::mem::take(&mut self.kept)
    }

    /// Whether the clock is to be asked for another picture.
    pub fn waiting(&self) -> bool {
        self.given_in.is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::mpsc;

    use super::*;

    #[derive(Default)]
    struct Fake {
        rate: AtomicU64,
        hidden: AtomicBool,
        waits: AtomicUsize,
        /// Whether `wait` says that it waited for the screen.
        screen_waits: bool,
    }

    impl Screen for Fake {
        fn rate(&self) -> Option<f64> {
            Some(self.rate.load(Ordering::SeqCst) as f64).filter(|rate| *rate > 0.0)
        }

        fn hidden(&self) -> bool {
            self.hidden.load(Ordering::SeqCst)
        }

        fn wait(&self) -> bool {
            self.waits.fetch_add(1, Ordering::SeqCst);
            self.screen_waits
        }
    }

    fn fake(rate: u64, screen_waits: bool) -> Arc<Fake> {
        Arc::new(Fake {
            rate: AtomicU64::new(rate),
            screen_waits,
            ..Fake::default()
        })
    }

    /// The time that `pictures` pictures take, asked for one after the other as the engine does,
    /// from before the one that goes ahead of them: a thread that is held up can then only make
    /// it longer, never shorter.
    fn time_of(clock: &Clock, pictures: u32) -> Duration {
        let (sender, receiver) = mpsc::channel();
        let ask = || {
            let sender = sender.clone();
            clock.next_picture(move || {
                let _ = sender.send(Instant::now());
            });
            receiver.recv_timeout(Duration::from_secs(5)).unwrap()
        };
        let start = Instant::now();
        let mut last = ask();
        for _ in 0..pictures {
            last = ask();
        }
        last - start
    }

    #[test]
    fn a_picture_lasts_as_long_as_the_screen_says() {
        for rate in [60.0, 120.0, 144.0, 165.0] {
            assert_eq!(period(Some(rate)), Duration::from_secs_f64(1.0 / rate));
        }
        for unknown in [None, Some(0.0), Some(f64::NAN)] {
            assert_eq!(period(unknown), Duration::from_secs_f64(1.0 / UNKNOWN_RATE));
        }
    }

    #[test]
    fn no_more_pictures_are_handed_over_than_the_screen_shows() {
        let start = Instant::now();
        let mut due = None;
        let (mut now, mut shown) = (start, 0);
        // A window that asks for picture after picture, for a second.
        while now < start + Duration::from_secs(1) {
            if held_back(&mut due, now, Some(60.0), false).is_zero() {
                shown += 1;
            }
            now += Duration::from_millis(1);
        }
        assert!((60..=64).contains(&shown), "{shown}");
    }

    #[test]
    fn a_picture_that_is_in_time_is_not_held_back() {
        let start = Instant::now();
        let mut due = None;
        // One for each picture of a screen of 59.94 that the system calls 59.
        for picture in 0..600 {
            let now = start + Duration::from_secs_f64(f64::from(picture) / 59.94);
            assert_eq!(held_back(&mut due, now, Some(59.0), false), Duration::ZERO);
        }
        // After a rest two may follow each other at once, and the third waits.
        let now = start + Duration::from_secs(20);
        assert_eq!(held_back(&mut due, now, Some(60.0), false), Duration::ZERO);
        assert_eq!(held_back(&mut due, now, Some(60.0), false), Duration::ZERO);
        let wait = held_back(&mut due, now, Some(60.0), false);
        assert!(wait > Duration::from_millis(15), "{wait:?}");
        // The one that was left out is not counted: it is shown when the window draws again.
        assert_eq!(
            held_back(&mut due, now + wait, Some(60.0), false),
            Duration::ZERO
        );
    }

    #[test]
    fn a_new_page_does_not_wait_behind_two_pictures_of_the_old_one() {
        let start = Instant::now();
        let ms = |ms| start + Duration::from_millis(ms);
        let mut due = None;
        // The window draws twice after an input, and then the page's new picture is there.
        for now in [ms(0), ms(2)] {
            assert_eq!(held_back(&mut due, now, Some(60.0), false), Duration::ZERO);
        }
        assert!(!held_back(&mut due, ms(5), Some(60.0), false).is_zero());
        assert_eq!(held_back(&mut due, ms(5), Some(60.0), true), Duration::ZERO);
        // No more than that: the next one waits, new page or not.
        assert!(!held_back(&mut due, ms(6), Some(60.0), true).is_zero());
    }

    #[test]
    fn a_picture_with_nothing_new_waits_for_the_next_one_of_a_moving_page() {
        // A window that no other test uses, with no screen of its own: 60 pictures a second.
        let window = 902;
        let start = Instant::now();
        let ms = |ms| start + Duration::from_millis(ms);
        let mut due = None;
        // The page's picture was taken at 0: until 25 ms the next one is on its way.
        assert_eq!(
            window_wait(&mut due, window, ms(10), false, Some(start)),
            Duration::from_secs_f64(1.5 / 60.0) - Duration::from_millis(10)
        );
        assert_eq!(due, None, "One that is left out is not counted");
        // The page's next picture is not held.
        assert!(window_wait(&mut due, window, ms(10), true, Some(ms(10))).is_zero());
        // The page has stopped: what the window changed is shown.
        assert!(window_wait(&mut due, window, ms(36), false, Some(ms(10))).is_zero());
        // With no page there is nothing to wait for.
        assert!(window_wait(&mut None, window, start, false, None).is_zero());
    }

    #[test]
    fn new_pages_are_held_to_the_rate_of_the_screen_too() {
        let start = Instant::now();
        let mut due = None;
        let (mut now, mut shown) = (start, 0);
        while now < start + Duration::from_secs(1) {
            if held_back(&mut due, now, Some(60.0), true).is_zero() {
                shown += 1;
            }
            now += Duration::from_millis(1);
        }
        assert!((60..=65).contains(&shown), "{shown}");
    }

    #[cfg(feature = "window")]
    #[test]
    fn a_page_picture_that_was_taken_is_new_until_the_window_shows_it() {
        // Pictures of pages and a clock of its own: no other test and no busy machine has a
        // say. The window has no screen of its own: 60 pictures a second.
        let (mut pages, window) = (Pages::new(), 901);
        let start = Instant::now();
        let ms = |ms| start + Duration::from_millis(ms);
        let mut due = None;
        assert!(pages.picture_wait(&mut due, window, start).is_zero());
        assert!(pages.picture_wait(&mut due, window, start).is_zero());
        pages.take(start);
        // A third at once: only a new picture of the page may be this early.
        assert!(pages.picture_wait(&mut due, window, start).is_zero());
        // It has been shown: the next one waits, also when the page has stopped.
        assert!(!pages.picture_wait(&mut due, window, ms(26)).is_zero());
        // While the page moves, one with nothing new waits though the screen is ready for it.
        pages.take(ms(1000));
        assert!(pages.picture_wait(&mut due, window, ms(1000)).is_zero());
        assert!(!pages.picture_wait(&mut due, window, ms(1020)).is_zero());
        assert!(pages.picture_wait(&mut due, window, ms(1026)).is_zero());
    }

    #[cfg(feature = "window")]
    #[test]
    fn take_picture_uses_the_pictures_of_the_program() {
        // `take_picture` also sets `DUE`, by which `would_leave_out` answers for the whole
        // program for a while: the test runs in a program of its own.
        const RUN: &str = "PRECK_SHELL_PICTURE_RUN";
        const TEST: &str = "pace::tests::take_picture_uses_the_pictures_of_the_program";
        if std::env::var_os(RUN).is_none() {
            let program = std::env::current_exe().expect("this program");
            let status = std::process::Command::new(program)
                .args(["--exact", TEST, "--nocapture"])
                .env(RUN, "1")
                .status()
                .expect("started");
            assert!(status.success(), "the run failed");
            return;
        }
        // A window that no other test uses, and that has shown no picture: after one of a page
        // was taken, its first is new and due.
        let window = 903;
        page_picture_taken();
        assert!(take_picture(&mut None, window));
        assert!(pages().shown.iter().any(|(other, _)| *other == window));
    }

    #[test]
    fn a_taken_page_picture_is_counted_for_the_program() {
        // Other tests may take pictures too: the count only grows.
        let before = pages().taken;
        page_picture_taken();
        assert!(pages().taken > before);
    }

    /// The pictures that each of `windows` shows in a second in which all of them ask for
    /// picture after picture, in turns.
    fn shown_in_a_second<const N: usize>(windows: [isize; N]) -> [u32; N] {
        let start = Instant::now();
        let (mut due, mut shown) = ([None; N], [0; N]);
        let mut now = start;
        while now < start + Duration::from_secs(1) {
            for (index, window) in windows.into_iter().enumerate() {
                if held_window(&mut due[index], window, now, false).is_zero() {
                    shown[index] += 1;
                }
            }
            now += Duration::from_micros(500);
        }
        shown
    }

    // The tests run beside each other: each has window numbers of its own.

    #[test]
    fn pictures_are_held_to_the_rate_of_the_screen_before_the_clock_has_run() {
        // No clock and no picture asked for, as when a window has just opened.
        for (rate, pictures) in [(144, 144..=150), (120, 120..=125), (0, 60..=64)] {
            let screen = fake(rate, false);
            hold_to(1, screen.clone());
            let [shown] = shown_in_a_second([1]);
            assert!(pictures.contains(&shown), "{rate}: {shown}");
        }
    }

    #[test]
    fn each_window_is_held_to_the_rate_of_its_own_screen() {
        // Neither is the usual rate of 60: a window that lost its screen is noticed.
        let (fast, slow) = (fake(144, false), fake(100, false));
        hold_to(2, fast.clone());
        // The window that was opened last does not count for the others.
        hold_to(3, slow.clone());
        let [first, second] = shown_in_a_second([2, 3]);
        assert!((144..=150).contains(&first), "{first}");
        assert!((100..=104).contains(&second), "{second}");

        // The first is moved to another screen, or its screen's rate is changed.
        fast.rate.store(75, Ordering::SeqCst);
        let [first, second] = shown_in_a_second([2, 3]);
        assert!((75..=79).contains(&first), "{first}");
        assert!((100..=104).contains(&second), "{second}");
        drop(slow);
    }

    #[test]
    fn a_window_with_no_screen_is_held_to_the_usual_rate() {
        let gone = fake(144, false);
        hold_to(4, gone.clone());
        assert_eq!(held_to_rate(4), Some(144.0));
        drop(gone);
        // Windows may give a new window the handle of an old one: the newer screen counts.
        let gone = fake(75, false);
        let older = fake(144, false);
        hold_to(4, older.clone());
        hold_to(4, gone.clone());
        assert_eq!(held_to_rate(4), Some(75.0));
        drop(older);
        // Its clock has gone, and with it the screen: nothing keeps it here.
        drop(gone);
        assert_eq!(held_to_rate(4), Some(60.0));
        assert_eq!(held_to_rate(5), Some(60.0));
    }

    #[test]
    fn a_redraw_that_got_lost_is_asked_for_again_until_it_is_given_up() {
        let (start, again) = (Instant::now(), Duration::from_millis(16));
        let mut redraws = Redraws::new();
        redraws.owe(1, start + again, again);
        assert_eq!(redraws.due(start), Vec::<isize>::new());
        for ask in 1..=REDRAW_ASKS {
            assert_eq!(redraws.next(), Some(start + again * ask));
            assert_eq!(redraws.due(start + again * ask), vec![1], "{ask}");
        }
        assert_eq!(redraws.next(), None);
    }

    #[test]
    fn each_window_is_asked_again_after_a_picture_of_its_own_screen() {
        let start = Instant::now();
        let (fast, slow) = (Duration::from_millis(7), Duration::from_millis(16));
        let mut redraws = Redraws::new();
        redraws.owe(1, start, fast);
        redraws.owe(2, start, slow);
        assert_eq!(redraws.due(start), vec![1, 2]);
        assert_eq!(redraws.due(start + fast), vec![1]);
        assert_eq!(redraws.due(start + slow), vec![1, 2]);
    }

    #[test]
    fn the_newer_time_of_a_redraw_replaces_the_older() {
        let (start, again) = (Instant::now(), Duration::from_millis(16));
        let mut redraws = Redraws::new();
        // Also one that is overdue: it would come right behind the picture just shown.
        redraws.owe(1, start, again);
        redraws.owe(1, start + again, again);
        assert_eq!(redraws.due(start), Vec::<isize>::new());
        assert_eq!(redraws.next(), Some(start + again));
        redraws.owe(1, start, again);
        assert_eq!(redraws.due(start), vec![1]);
    }

    #[test]
    fn a_window_that_has_shown_a_picture_is_owed_no_redraw() {
        let (start, again) = (Instant::now(), Duration::from_millis(16));
        let mut redraws = Redraws::new();
        redraws.owe(1, start, again);
        redraws.owe(2, start, again);
        redraws.shown(1);
        assert_eq!(redraws.due(start), vec![2]);
        redraws.shown(2);
        assert_eq!(redraws.next(), None);
    }

    #[test]
    fn a_timer_keeps_to_its_grid() {
        let anchor = Instant::now();
        let period = Duration::from_millis(10);
        for (now, next) in [(0, 10), (3, 10), (19, 20), (20, 30), (47, 50)] {
            assert_eq!(
                next_on_grid(anchor, period, anchor + Duration::from_millis(now)),
                anchor + Duration::from_millis(next),
                "{now}"
            );
        }
    }

    #[test]
    fn a_timer_runs_at_the_screens_rate_and_follows_another_screen() {
        let clock = Clock::default();
        clock.set_screen(fake(50, false));
        // Ten pictures at 50 a second are 200 ms.
        let slow = time_of(&clock, 10);
        assert!(slow >= Duration::from_millis(180), "{slow:?}");
        clock.set_screen(fake(500, false));
        // At 500 a second they are 20 ms, but a busy machine does not always wake the thread in
        // time: the best of several tries counts. At the old rate none is under 200 ms.
        let fast = (0..10).map(|_| time_of(&clock, 10)).min().unwrap();
        assert!(fast < Duration::from_millis(150), "{fast:?}");
        assert_eq!(
            clock.timing(),
            Timing {
                rate: Some(500.0),
                by_the_screen: false,
            }
        );
    }

    #[test]
    fn the_screen_is_waited_for_once_a_picture() {
        let clock = Clock::default();
        let screen = fake(1000, true);
        clock.set_screen(screen.clone());
        time_of(&clock, 4);
        assert_eq!(screen.waits.load(Ordering::SeqCst), 5);
        assert_eq!(clock.ticks(), 5);
        assert!(clock.timing().by_the_screen);
    }

    #[test]
    fn a_screen_that_answers_at_once_does_not_make_the_clock_run_away() {
        let clock = Clock::default();
        clock.set_screen(fake(50, true));
        // Not under half a period each: ten pictures are 100 ms at the least.
        let took = time_of(&clock, 10);
        assert!(took >= Duration::from_millis(90), "{took:?}");
    }

    #[test]
    fn nothing_asked_costs_nothing() {
        let clock = Clock::default();
        let screen = fake(1000, true);
        clock.set_screen(screen.clone());
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(screen.waits.load(Ordering::SeqCst), 0);
        time_of(&clock, 0);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(screen.waits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_hidden_window_is_given_no_picture_until_it_is_shown() {
        let clock = Clock::default();
        let screen = fake(1000, false);
        screen.hidden.store(true, Ordering::SeqCst);
        clock.set_screen(screen.clone());
        assert!(clock.hidden());
        let (sender, receiver) = mpsc::channel();
        clock.next_picture(move || {
            let _ = sender.send(());
        });
        assert!(receiver.recv_timeout(Duration::from_millis(250)).is_err());
        assert_eq!(clock.ticks(), 0);
        screen.hidden.store(false, Ordering::SeqCst);
        assert!(receiver.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    fn moved(x: f32) -> Input {
        Input::Moved { x, y: 1.0 }
    }

    fn wheel(lines: bool, dy: f32, x: f32) -> Input {
        Input::Wheel {
            lines,
            dx: 0.5,
            dy,
            x,
            y: 2.0,
        }
    }

    #[test]
    fn the_first_input_goes_at_once_and_the_newest_place_counts() {
        let mut gather = Gather::default();
        assert!(!gather.waiting());
        assert_eq!(gather.arrived(moved(1.0), 7), [moved(1.0)]);
        assert!(gather.waiting());
        assert_eq!(gather.arrived(moved(2.0), 7), []);
        assert_eq!(gather.arrived(moved(3.0), 7), []);
        assert_eq!(gather.due(7), []);
        assert_eq!(gather.due(8), [moved(3.0)]);
        // Once for each picture: what follows waits for the one after.
        assert_eq!(gather.arrived(moved(4.0), 8), []);
        assert_eq!(gather.due(9), [moved(4.0)]);
        // A picture with no input: the next one is not held.
        assert_eq!(gather.due(10), []);
        assert!(!gather.waiting());
        assert_eq!(gather.arrived(moved(5.0), 10), [moved(5.0)]);
    }

    #[test]
    fn the_turns_of_the_wheel_are_added_and_each_unit_by_itself() {
        let mut gather = Gather::default();
        gather.arrived(wheel(true, 1.0, 1.0), 0);
        gather.arrived(wheel(true, 1.0, 2.0), 0);
        gather.arrived(moved(9.0), 0);
        gather.arrived(wheel(false, 30.0, 3.0), 0);
        gather.arrived(wheel(true, -3.0, 4.0), 0);
        assert_eq!(
            gather.due(1),
            [
                moved(9.0),
                wheel(false, 30.0, 3.0),
                Input::Wheel {
                    lines: true,
                    dx: 1.0,
                    dy: -2.0,
                    x: 4.0,
                    y: 2.0,
                },
            ]
        );
    }

    #[test]
    fn a_button_takes_what_waits_before_it() {
        let mut gather = Gather::default();
        gather.arrived(moved(1.0), 0);
        gather.arrived(moved(2.0), 0);
        assert_eq!(gather.all(), [moved(2.0)]);
        assert_eq!(gather.all(), []);
    }

    #[test]
    fn input_in_a_later_picture_does_not_wait_for_the_window_to_look() {
        let mut gather = Gather::default();
        gather.arrived(moved(1.0), 0);
        assert_eq!(gather.arrived(moved(2.0), 3), [moved(2.0)]);
    }
}
