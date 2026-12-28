// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What `--stats` measures: the cost of getting each picture of the page into the window.

use std::fmt::Write as _;
use std::time::Duration;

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

#[derive(Debug, Default)]
pub struct Stats {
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

    #[test]
    fn an_empty_report_does_not_divide_by_zero() {
        assert!(
            Stats::default()
                .report()
                .contains("pictures of the page: 0")
        );
    }
}
