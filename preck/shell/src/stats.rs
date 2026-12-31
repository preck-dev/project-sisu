// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `--stats` measures: the cost of getting each picture of the page into the window.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The most seconds that the report lists: the latest ones.
const SECONDS_KEPT: usize = 600;

/// What became of one picture of a window, as the drawing with the card tells it.
#[derive(Clone, Copy, Debug)]
pub enum Handed {
    /// Left out, so that no more are handed over than the screen shows.
    HeldBack,
    HandedOver {
        window: isize,
        wait: Duration,
        draw: Duration,
        hand_over: Duration,
        /// The swap chain's numbers of the last picture that the screen has shown and of
        /// the refresh that showed it, where it says.
        on_screen: Option<(u32, u32)>,
    },
}

/// What the drawing told since the window last looked.
static HANDED: Mutex<Vec<(Instant, Handed)>> = Mutex::new(Vec::new());

/// Keeps `handed` until [`Stats::take_handed`].
pub fn handed(handed: Handed) {
    HANDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((Instant::now(), handed));
}

/// How long the two parts of getting one picture out of the engine took.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameTiming {
    /// Servo drawing the page into its rendering context.
    pub paint: Duration,
    /// Reading the pixels back and turning them the right way up.
    pub read_back: Duration,
}

/// A running total and the largest value seen.
#[derive(Clone, Copy, Debug, Default)]
struct Series {
    total: Duration,
    largest: Duration,
}

impl Series {
    fn add(&mut self, value: Duration) {
        self.total += value;
        self.largest = self.largest.max(value);
    }

    fn short(&self, count: u64) -> String {
        if count == 0 {
            return "-".to_string();
        }
        format!(
            "{:.1}/{:.1}",
            self.total.as_secs_f64() * 1000.0 / count as f64,
            self.largest.as_secs_f64() * 1000.0
        )
    }

    fn describe(&self, count: u64) -> String {
        if count == 0 {
            return "-".to_string();
        }
        let mean = self.total.as_secs_f64() * 1000.0 / count as f64;
        format!(
            "{mean:.2} ms on average, {:.2} ms at most",
            self.largest.as_secs_f64() * 1000.0
        )
    }
}

/// What happened in one second.
#[derive(Debug, Default)]
struct Second {
    /// Pictures of the page taken from the engine.
    pages: u64,
    paint: Series,
    copy: Series,
    /// The screen's rate and the page's size at the last of them.
    rate: Option<f64>,
    size: (u32, u32),
    handed: u64,
    held_back: u64,
    wait: Series,
    draw: Series,
    hand_over: Series,
    /// Pictures that the screen was seen to show, those that it was seen to pass over, and
    /// whether it said anything at all.
    shown: u64,
    left_out: u64,
    /// The screen's refreshes that went by, as the same numbers count them.
    refreshes: u64,
    /// The screen gave a number of its last picture, but none of its refresh.
    no_refresh_count: bool,
    screen_said: bool,
}

#[derive(Debug, Default)]
pub struct Stats {
    /// When the first second began.
    began: Option<Instant>,
    seconds: BTreeMap<u64, Second>,
    /// The numbers of the last picture that each window's screen showed, and of its refresh.
    on_screen: HashMap<isize, (u32, u32)>,
    /// What draws, in the report's words.
    drawn_by: Vec<String>,
    /// The window whose picture was handed over last; 0 before there is one.
    window: isize,
    frames: u64,
    width: u32,
    height: u32,
    paint: Series,
    read_back: Series,
    image: Series,
    /// Timed redraws of the whole window with the picture in it, and how many.
    redraw: Series,
    redraws: u64,
}

impl Stats {
    /// Records one picture: how long the engine took, how long making the Iced image took, and
    /// its size in pixels.
    pub fn record(&mut self, timing: FrameTiming, image: Duration, width: u32, height: u32) {
        self.frames += 1;
        self.width = width;
        self.height = height;
        self.paint.add(timing.paint);
        self.read_back.add(timing.read_back);
        self.image.add(image);
    }

    fn second(&mut self, at: Instant) -> &mut Second {
        let began = *self.began.get_or_insert(at);
        let number = at.saturating_duration_since(began).as_secs();
        while self.seconds.len() >= SECONDS_KEPT && !self.seconds.contains_key(&number) {
            self.seconds.pop_first();
        }
        self.seconds.entry(number).or_default()
    }

    /// What draws the window and the pages, and the card of the screen. The last call counts.
    pub fn drawn_by(&mut self, lines: Vec<String>) {
        self.drawn_by = lines;
    }

    /// The handle of the window whose picture was handed over last; 0 before there is one.
    pub fn window(&self) -> isize {
        self.window
    }

    /// A picture of the page was taken at `at`, on a screen of `rate`; `copy` is all that it
    /// took to get it out of the engine and into the window's image.
    pub fn record_second(
        &mut self,
        at: Instant,
        paint: Duration,
        copy: Duration,
        rate: Option<f64>,
        size: (u32, u32),
    ) {
        let second = self.second(at);
        second.pages += 1;
        second.paint.add(paint);
        second.copy.add(copy);
        second.rate = rate;
        second.size = size;
    }

    /// Takes in what [`handed`] has kept.
    pub fn take_handed(&mut self) {
        let kept = std::mem::take(&mut *HANDED.lock().unwrap_or_else(PoisonError::into_inner));
        for (at, handed) in kept {
            self.record_handed(at, handed);
        }
    }

    fn record_handed(&mut self, at: Instant, handed: Handed) {
        let Handed::HandedOver {
            window,
            wait,
            draw,
            hand_over,
            on_screen,
        } = handed
        else {
            self.second(at).held_back += 1;
            return;
        };
        self.window = window;
        // The screen's last picture is asked after each one that is handed over, and two
        // refreshes can lie between two askings. So of the pictures since the last asking, as
        // many count as shown as there were refreshes; the others were replaced before the
        // screen showed them.
        let new = on_screen.and_then(|(number, refresh)| {
            match self.on_screen.insert(window, (number, refresh)) {
                Some((before, _)) if before == number => None,
                Some((before, then)) if before < number => {
                    let pictures = u64::from(number - before);
                    let refreshes = u64::from(refresh.wrapping_sub(then));
                    let shown = pictures.min(refreshes.max(1));
                    Some((shown, pictures - shown, refreshes))
                },
                // The first, or a new swap chain, which counts from the start again.
                _ => Some((1, 0, 0)),
            }
        });
        let second = self.second(at);
        second.handed += 1;
        second.wait.add(wait);
        second.draw.add(draw);
        second.hand_over.add(hand_over);
        second.screen_said |= on_screen.is_some();
        second.no_refresh_count |= on_screen.is_some_and(|(_, refresh)| refresh == 0);
        if let Some((shown, left_out, refreshes)) = new {
            second.shown += shown;
            second.left_out += left_out;
            second.refreshes += refreshes;
        }
    }

    fn report_seconds(&self, out: &mut String) {
        for line in &self.drawn_by {
            let _ = writeln!(out, "{line}");
        }
        for (number, second) in &self.seconds {
            let screen = if second.no_refresh_count {
                // Then it is not known how many of them a refresh took with it.
                format!(
                    "at least {} and at most {} new (the screen counts no refreshes)",
                    second.shown,
                    second.shown + second.left_out
                )
            } else if second.screen_said {
                format!(
                    "{} new, {} left out, in {} refreshes",
                    second.shown, second.left_out, second.refreshes
                )
            } else {
                "not said".to_string()
            };
            let rate = second
                .rate
                .map_or("?".to_string(), |rate| format!("{rate:.0}"));
            let _ = writeln!(
                out,
                "second {number}: on the screen {screen}; handed over {}, held back {}, \
                 pages {}; painting {}, copying {}, waiting {}, drawing {}, handing over {} \
                 (ms, mean/most); {rate} Hz, page {}x{}",
                second.handed,
                second.held_back,
                second.pages,
                second.paint.short(second.pages),
                second.copy.short(second.pages),
                second.wait.short(second.handed),
                second.draw.short(second.handed),
                second.hand_over.short(second.handed),
                second.size.0,
                second.size.1,
            );
        }
    }

    /// Records the time one redraw of the whole window took.
    pub fn record_redraw(&mut self, took: Duration) {
        self.redraws += 1;
        self.redraw.add(took);
    }

    /// The report that `--stats` prints.
    pub fn report(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "pictures of the page: {} (the last one {}x{} pixels, {} bytes)",
            self.frames,
            self.width,
            self.height,
            u64::from(self.width) * u64::from(self.height) * 4
        );
        let _ = writeln!(
            out,
            "  (taken from the engine, not what the screen showed as new: etc/screen-reading)"
        );
        let _ = writeln!(
            out,
            "  the engine drawing the page:       {}",
            self.paint.describe(self.frames)
        );
        let _ = writeln!(
            out,
            "  reading the pixels back, flipping: {}",
            self.read_back.describe(self.frames)
        );
        let _ = writeln!(
            out,
            "  making the image for Iced:         {}",
            self.image.describe(self.frames)
        );
        let _ = writeln!(
            out,
            "  the whole window drawn, with the picture in it, and read back ({} times): {}",
            self.redraws,
            self.redraw.describe(self.redraws)
        );
        self.report_seconds(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_every_part() {
        let mut stats = Stats::default();
        stats.record(
            FrameTiming {
                paint: Duration::from_millis(4),
                read_back: Duration::from_millis(2),
            },
            Duration::from_millis(1),
            800,
            600,
        );
        let report = stats.report();
        assert!(
            report.contains("pictures of the page: 1 (the last one 800x600 pixels, 1920000 bytes)")
        );
        assert!(report.contains("4.00 ms on average"));
        assert!(report.contains("2.00 ms on average"));
    }

    fn over(window: isize, on_screen: Option<(u32, u32)>) -> Handed {
        Handed::HandedOver {
            window,
            wait: Duration::from_millis(1),
            draw: Duration::from_millis(3),
            hand_over: Duration::from_millis(2),
            on_screen,
        }
    }

    #[test]
    fn each_second_says_what_the_screen_showed_and_left_out() {
        let mut stats = Stats::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        stats.drawn_by(vec!["the window's card: one".to_string()]);
        stats.record_second(
            at(0),
            Duration::from_millis(4),
            Duration::from_millis(6),
            Some(180.0),
            (1100, 759),
        );
        // 7 again is no new picture. From 7 to 10 in one refresh, two were never shown. From
        // 11 to 13 in two refreshes, both were, though only the second was asked about.
        for (ms, numbers) in [
            (10, (7, 100)),
            (20, (7, 100)),
            (30, (10, 101)),
            (40, (11, 103)),
            (45, (13, 105)),
        ] {
            stats.record_handed(at(ms), over(1, Some(numbers)));
        }
        stats.record_handed(at(50), Handed::HeldBack);
        // Another window counts for itself, and a new swap chain starts again without a gap.
        stats.record_handed(at(1100), over(2, Some((500, 900))));
        stats.record_handed(at(1200), over(1, Some((2, 3))));
        // A screen that counts no refreshes, as a virtual one: only bounds can be said.
        stats.record_handed(at(2100), over(3, Some((7, 0))));
        stats.record_handed(at(2200), over(3, Some((10, 0))));
        let report = stats.report();
        assert!(report.contains("the window's card: one\n"), "{report}");
        assert!(
            report.contains(
                "second 0: on the screen 5 new, 2 left out, in 5 refreshes; handed over 5, \
                 held back 1, pages 1; \
                 painting 4.0/4.0, copying 6.0/6.0, waiting 1.0/1.0, drawing 3.0/3.0, \
                 handing over 2.0/2.0 (ms, mean/most); 180 Hz, page 1100x759"
            ),
            "{report}"
        );
        assert!(
            report.contains(
                "second 1: on the screen 2 new, 0 left out, in 0 refreshes; handed over 2"
            ),
            "{report}"
        );
        assert!(
            report.contains(
                "second 2: on the screen at least 2 and at most 4 new \
                 (the screen counts no refreshes); handed over 2"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_screen_that_says_nothing_is_not_counted_as_nothing_new() {
        let mut stats = Stats::default();
        stats.record_handed(Instant::now(), over(1, None));
        assert!(
            stats
                .report()
                .contains("second 0: on the screen not said; handed over 1")
        );
    }

    #[test]
    fn only_the_latest_seconds_are_kept() {
        let mut stats = Stats::default();
        let start = Instant::now();
        for second in 0..SECONDS_KEPT as u64 + 2 {
            stats.record_handed(start + Duration::from_secs(second), Handed::HeldBack);
        }
        assert_eq!(stats.seconds.len(), SECONDS_KEPT);
        assert_eq!(stats.seconds.keys().next(), Some(&2));
    }

    #[test]
    fn an_empty_report_does_not_divide_by_zero() {
        assert!(
            Stats::default()
                .report()
                .contains("pictures of the page: 0")
        );
    }
}
