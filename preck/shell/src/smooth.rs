// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `--check-smooth` (issue #1220): what it does, its arithmetic and its report.
//!
//! Nothing here needs a window or the engine. Every time is a [`Duration`] since the run began.
//! The window's part, which does what [`Script::tick`] says and tells [`Recorder`] what
//! happened, is `app/smooth.rs`.

use std::fmt::Write as _;
use std::time::Duration;

use crate::card_list::is_the_processor;
use crate::drawing::{Adapter, Drawer};

/// How long the page is scrolled.
const SCROLL: Duration = Duration::from_secs(10);
/// How often the wheel changes its direction, so that a short page still moves.
const TURN: Duration = Duration::from_secs(2);
/// A step of the wheel that no picture of the page has answered at a turn, this long after the
/// last picture: the page stood still at its end. Well above what one slow picture takes.
const STOOD_STILL: Duration = Duration::from_millis(500);
/// How many rows the program's own page has: enough for [`TURN`] at 400 steps a second.
const ROWS: u32 = 700;
/// The rest after the page has loaded, and between the parts.
const SETTLE: Duration = Duration::from_millis(500);
/// How long the page may take to load before the run goes on without it.
const LOAD_LIMIT: Duration = Duration::from_secs(30);
/// How many times a tab, and the menu, is opened and closed.
const ROUNDS: u32 = 20;
/// The longest that the opening and closing of a tab, or of the menu, may take in all.
const ROUNDS_LIMIT: Duration = Duration::from_secs(10);
/// The longest that one opening or closing is waited for.
const ANSWER_LIMIT: Duration = Duration::from_secs(1);

/// The three parts of the run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part {
    Scroll,
    Tab,
    Menu,
}

impl Part {
    const ALL: [Part; 3] = [Part::Scroll, Part::Tab, Part::Menu];

    fn heading(self) -> &'static str {
        match self {
            Part::Scroll => "scrolling with the wheel",
            Part::Tab => "opening and closing a tab",
            Part::Menu => "opening and closing the menu",
        }
    }
}

/// How many letters are typed into a page, and how often its menu button is pressed.
const LETTERS: usize = 29;
const PRESSES: usize = 10;
/// The longest that the page's answer to one of those is waited for.
const PAGE_LIMIT: Duration = Duration::from_secs(5);

/// What is done in a person's page, when the run is asked to use it (issue #1871).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Use {
    Typing,
    Menu,
}

impl Use {
    fn times(self) -> usize {
        match self {
            Use::Typing => LETTERS,
            Use::Menu => PRESSES,
        }
    }
}

/// What the window is to do now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Do {
    /// One step of the wheel: down the page, or back up.
    Wheel {
        down: bool,
    },
    OpenTab,
    CloseTab,
    OpenMenu,
    CloseMenu,
    /// Look in the page for what [`Use`] needs, and answer whether it is there.
    Find(Use),
    /// Type one letter into the page, or press its menu button, and answer when the page's
    /// script has done with it.
    Use(Use),
    /// Print the report and end.
    Finish,
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Loading,
    /// The rest before a part.
    Rest {
        before: Part,
        since: Duration,
    },
    Scrolling {
        since: Duration,
        /// Which way the last step of the wheel went.
        down: bool,
    },
    /// Opening and closing: `done` actions so far, the last at `asked`.
    Rounds {
        part: Part,
        since: Duration,
        done: u32,
        asked: Duration,
    },
    /// In a person's page: `done` inputs given; `None` before it was looked for.
    Page {
        what: Use,
        done: Option<usize>,
    },
    Over,
}

/// The run, as a machine that is asked at every step of its clock what to do.
#[derive(Debug)]
pub struct Script {
    stage: Stage,
    /// Also use the page itself, after the window.
    uses_page: bool,
}

impl Default for Script {
    fn default() -> Self {
        Script {
            stage: Stage::Loading,
            uses_page: false,
        }
    }
}

impl Script {
    pub fn using_the_page() -> Script {
        Script {
            uses_page: true,
            ..Script::default()
        }
    }

    /// What to do at `now`. `loaded` says that the page has loaded and been drawn. `record` is
    /// told when a part begins and ends, and of each input.
    pub fn tick(&mut self, now: Duration, loaded: bool, record: &mut Recorder) -> Option<Do> {
        match self.stage {
            Stage::Loading => {
                if loaded || now >= LOAD_LIMIT {
                    record.loaded = loaded.then_some(now);
                    self.stage = Stage::Rest {
                        before: Part::Scroll,
                        since: now,
                    };
                }
                None
            },
            Stage::Rest { before, since } => {
                if now.saturating_sub(since) < SETTLE {
                    return None;
                }
                record.begin(before, now);
                if before == Part::Scroll {
                    self.stage = Stage::Scrolling {
                        since: now,
                        down: true,
                    };
                } else {
                    self.stage = Stage::Rounds {
                        part: before,
                        since: now,
                        done: 0,
                        asked: now,
                    };
                }
                self.tick(now, loaded, record)
            },
            Stage::Scrolling {
                since,
                down: before,
            } => {
                let gone = now.saturating_sub(since);
                if gone >= SCROLL {
                    record.turn(now);
                    record.end(now);
                    self.stage = Stage::Rest {
                        before: Part::Tab,
                        since: now,
                    };
                    return None;
                }
                let down = (gone.as_millis() / TURN.as_millis()).is_multiple_of(2);
                if down != before {
                    record.turn(now);
                    self.stage = Stage::Scrolling { since, down };
                }
                record.input(now);
                Some(Do::Wheel { down })
            },
            Stage::Rounds {
                part,
                since,
                done,
                asked,
            } => {
                // The next one only when the last one is on the screen.
                if record.waiting() && now.saturating_sub(asked) < ANSWER_LIMIT {
                    return None;
                }
                let opening = done.is_multiple_of(2);
                // It is never left open: the end is after a closing.
                if opening && (done >= 2 * ROUNDS || now.saturating_sub(since) >= ROUNDS_LIMIT) {
                    record.end(now);
                    self.stage = if part == Part::Tab {
                        Stage::Rest {
                            before: Part::Menu,
                            since: now,
                        }
                    } else if self.uses_page {
                        Stage::Page {
                            what: Use::Typing,
                            done: None,
                        }
                    } else {
                        Stage::Over
                    };
                    return None;
                }
                record.input(now);
                self.stage = Stage::Rounds {
                    part,
                    since,
                    done: done + 1,
                    asked: now,
                };
                Some(match (part, opening) {
                    (Part::Tab, true) => Do::OpenTab,
                    (Part::Tab, false) => Do::CloseTab,
                    (_, true) => Do::OpenMenu,
                    (_, false) => Do::CloseMenu,
                })
            },
            Stage::Page { what, done } => {
                if let Some(asked) = record.asked {
                    if now.saturating_sub(asked) < PAGE_LIMIT {
                        return None;
                    }
                    // Not answered in time: it counts as that long.
                    record.answered(now, done.is_some_and(|done| done > 0));
                }
                let used = &record.used[what as usize];
                let next = match done {
                    None => Some(Do::Find(what)),
                    Some(done) if used.found && done < what.times() => Some(Do::Use(what)),
                    Some(_) => None,
                };
                if let Some(action) = next {
                    record.ask(what, done.is_none(), now);
                    self.stage = Stage::Page {
                        what,
                        done: Some(done.map_or(0, |done| done + 1)),
                    };
                    return Some(action);
                }
                self.stage = match what {
                    Use::Typing => Stage::Page {
                        what: Use::Menu,
                        done: None,
                    },
                    Use::Menu => Stage::Over,
                };
                None
            },
            Stage::Over => Some(Do::Finish),
        }
    }
}

/// What was seen in one part.
#[derive(Debug, Default)]
struct Seen {
    began: Duration,
    ended: Duration,
    /// Whether the page stood still at its end before a turn of the wheel.
    stood_still: bool,
    /// Inputs that no picture has shown yet, and whether the next picture will.
    waiting: Vec<(Duration, bool)>,
    /// When each picture was drawn.
    pictures: Vec<Duration>,
    /// From an input to the drawing of the picture that shows it.
    answers: Vec<Duration>,
    engine: Vec<Duration>,
    copy: Vec<Duration>,
    window: Vec<Duration>,
    /// From the clock's start of a picture to the start of the engine's drawing.
    after_the_clock: Vec<Duration>,
}

/// Takes down what happened, part by part. What happens between parts is not counted.
#[derive(Debug, Default)]
pub struct Recorder {
    parts: [Seen; 3],
    now_in: Option<Part>,
    /// When the page had loaded, if it did in time.
    loaded: Option<Duration>,
    used: [Used; 2],
    /// Since when the page is asked for an answer.
    asked: Option<Duration>,
    /// About what, and whether it is the look for the thing to use.
    about: (usize, bool),
}

/// What became of the use of a page: whether it had the thing, and how long each answer took.
#[derive(Debug, Default)]
struct Used {
    found: bool,
    answers: Vec<Duration>,
}

impl Recorder {
    fn seen(&mut self) -> Option<&mut Seen> {
        let part = self.now_in?;
        Some(&mut self.parts[part as usize])
    }

    fn begin(&mut self, part: Part, now: Duration) {
        self.now_in = Some(part);
        if let Some(seen) = self.seen() {
            seen.began = now;
        }
    }

    fn ask(&mut self, what: Use, look: bool, now: Duration) {
        self.asked = Some(now);
        self.about = (what as usize, look);
    }

    /// The page answered at `at`: `yes` is whether it found, or did, what was asked.
    pub fn answered(&mut self, at: Duration, yes: bool) {
        let Some(asked) = self.asked.take() else {
            return;
        };
        let (what, look) = self.about;
        if look {
            self.used[what].found = yes;
        } else if yes {
            self.used[what].answers.push(at.saturating_sub(asked));
        }
    }

    fn end(&mut self, now: Duration) {
        if let Some(seen) = self.seen() {
            seen.ended = now;
        }
        self.now_in = None;
    }

    /// An input was given to the window. A step of the wheel is shown by a picture with a new
    /// picture of the page in it; what opens or closes is shown by the window's next picture.
    fn input(&mut self, at: Duration) {
        let at_once = self.now_in != Some(Part::Scroll);
        if let Some(seen) = self.seen() {
            seen.waiting.push((at, at_once));
        }
    }

    /// The wheel turns round, or stops. A step that no picture of the page has answered moved
    /// nothing, or came too late to be seen: it is not timed against what comes after.
    fn turn(&mut self, now: Duration) {
        if let Some(seen) = self.seen() {
            let last = seen.pictures.last().copied().unwrap_or(seen.began);
            if seen.waiting.iter().any(|(_, shown)| !shown) &&
                now.saturating_sub(last) >= STOOD_STILL
            {
                seen.stood_still = true;
            }
            seen.waiting.retain(|(_, shown)| *shown);
        }
    }

    fn waiting(&mut self) -> bool {
        self.seen().is_some_and(|seen| !seen.waiting.is_empty())
    }

    /// The engine drew the page in `engine`, and the picture was copied out of it in `copy`.
    pub fn page(&mut self, engine: Duration, copy: Duration) {
        if let Some(seen) = self.seen() {
            seen.engine.push(engine);
            seen.copy.push(copy);
            for (_, next) in &mut seen.waiting {
                *next = true;
            }
        }
    }

    /// The engine began to draw this long after the clock started the picture.
    pub fn after_the_clock(&mut self, after: Option<Duration>) {
        if let Some(seen) = self.seen() {
            seen.after_the_clock.extend(after);
        }
    }

    /// The window drew a picture that is not the one before it.
    pub fn picture(&mut self, at: Duration) {
        if let Some(seen) = self.seen() {
            seen.pictures.push(at);
            seen.waiting.retain(|(input, shown)| {
                if *shown {
                    seen.answers.push(at.saturating_sub(*input));
                }
                !*shown
            });
        }
    }

    /// Drawing the window and putting it on the screen took `took`.
    pub fn window(&mut self, took: Duration) {
        if let Some(seen) = self.seen() {
            seen.window.push(took);
        }
    }

    /// Whether the page moved under the wheel.
    pub fn page_moved(&self) -> bool {
        !self.parts[Part::Scroll as usize].pictures.is_empty()
    }
}

/// The smallest value that `percent` of the values are not above. `None` with no values.
fn percentile(values: &[Duration], percent: usize) -> Option<Duration> {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted.get(rank - 1).copied()
}

fn milliseconds(value: Option<Duration>) -> String {
    value.map_or("-".to_string(), |value| {
        format!("{:.1} ms", value.as_secs_f64() * 1000.0)
    })
}

/// What the report says of the computer and of the window. It holds no address and no name of
/// a person, a computer or a folder.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub version: String,
    pub release: bool,
    pub system: &'static str,
    /// The name that OpenGL gives of what the engine draws with.
    pub renderer: Option<String>,
    pub cores: usize,
    /// The window and the page in it, in physical pixels.
    pub window: (u32, u32),
    pub page: (u32, u32),
    /// Pictures a second that the screen can show, if the system says.
    pub refresh: Option<u32>,
    /// Whether the screen itself starts the pictures, and not a timer.
    pub by_the_screen: bool,
    /// What draws the window, once it has drawn the page.
    pub window_drawer: Option<Drawer>,
    /// What `wgpu` draws with, where it draws the window.
    pub window_adapter: Option<Adapter>,
    /// The graphics driver and whether it draws the pages (`card_list::report_lines`).
    pub driver: Option<String>,
    /// Whether the pages on the card are on the window's adapter.
    pub adapters: Option<String>,
    /// How the page's picture reaches the window.
    pub picture: Option<String>,
    /// The run used the page too.
    pub uses_page: bool,
}

/// The report, which a person can send as it is.
pub fn report(facts: &Facts, record: &Recorder) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "=== smoothness report: send from here ===");
    let _ = writeln!(
        out,
        "version {}, {} build, {}",
        facts.version,
        if facts.release { "release" } else { "debug" },
        facts.system
    );
    let engine_draws = match &facts.renderer {
        Some(name) if is_the_processor(name) => format!("the processor ({name})"),
        Some(name) => format!("the graphics card ({name})"),
        None => "not known".to_string(),
    };
    let _ = writeln!(out, "the page is drawn by: {engine_draws}");
    let window_drawn = match facts.window_drawer {
        Some(Drawer::Card) => match &facts.window_adapter {
            Some(Adapter { name, stand_in }) if !name.is_empty() => {
                let what = if *stand_in {
                    "the system's stand-in"
                } else {
                    "the graphics card"
                };
                format!("{what} ({name})")
            },
            _ => "wgpu (the graphics card, or the system's stand-in for one)".to_string(),
        },
        Some(Drawer::Processor) => "the processor".to_string(),
        None => "not known".to_string(),
    };
    let _ = writeln!(out, "the window is drawn by: {window_drawn}");
    if let Some(driver) = &facts.driver {
        let _ = writeln!(out, "{driver}");
    }
    if let Some(adapters) = &facts.adapters {
        let _ = writeln!(out, "the pages' graphics adapter: {adapters}");
    }
    if let Some(way) = &facts.picture {
        let _ = writeln!(out, "the page's picture reaches the window: {way}");
    }
    let _ = writeln!(out, "processor cores: {}", facts.cores);
    let _ = writeln!(
        out,
        "window: {}x{} pixels, the page in it {}x{}",
        facts.window.0, facts.window.1, facts.page.0, facts.page.1
    );
    match facts.refresh {
        Some(rate) => {
            let _ = writeln!(out, "screen: {rate} pictures a second (Hz)");
        },
        None => {
            let _ = writeln!(out, "screen: refresh rate not known on this system");
        },
    }

    let _ = writeln!(
        out,
        "the pictures are started by: {}",
        if facts.by_the_screen {
            "the screen itself"
        } else {
            "a timer of the program (no wait for the screen here)"
        }
    );

    let mut dearest: Option<(Duration, &str, Part)> = None;
    for part in Part::ALL {
        let seen = &record.parts[part as usize];
        let seconds = seen.ended.saturating_sub(seen.began).as_secs_f64();
        let _ = writeln!(out, "{}, {seconds:.1} s:", part.heading());
        let a_second = if seconds > 0.0 {
            seen.pictures.len() as f64 / seconds
        } else {
            0.0
        };
        let _ = writeln!(out, "  pictures shown a second: {a_second:.1}");
        let between: Vec<Duration> = seen
            .pictures
            .windows(2)
            .map(|pair| pair[1].saturating_sub(pair[0]))
            .collect();
        let _ = writeln!(
            out,
            "  between two pictures: median {}, slowest 1% {}",
            milliseconds(percentile(&between, 50)),
            milliseconds(percentile(&between, 99))
        );
        if part == Part::Scroll {
            // Where the screen's rate is not known, neither is what was missed.
            if let Some(rate) = facts.refresh {
                let period = Duration::from_secs(1) / rate.max(1);
                let missed: u128 = between
                    .iter()
                    .map(|gap| {
                        ((gap.as_nanos() + period.as_nanos() / 2) / period.as_nanos())
                            .saturating_sub(1)
                    })
                    .sum();
                let _ = writeln!(out, "  pictures of the screen with no new one: {missed}");
            }
            let _ = writeln!(
                out,
                "  from the start of a picture to the engine's drawing: median {}, slowest 1% {}",
                milliseconds(percentile(&seen.after_the_clock, 50)),
                milliseconds(percentile(&seen.after_the_clock, 99))
            );
        }
        // A picture is on the screen when the window has been drawn, not when it begins.
        let window = percentile(&seen.window, 50);
        let shown = |answer: Duration| answer + window.unwrap_or_default();
        let _ = writeln!(
            out,
            "  from an input to the picture of it: median {}, slowest 1% {}",
            milliseconds(percentile(&seen.answers, 50).map(shown)),
            milliseconds(percentile(&seen.answers, 99).map(shown))
        );
        let engine = percentile(&seen.engine, 50);
        let copy = percentile(&seen.copy, 50);
        let _ = writeln!(
            out,
            "  one picture (medians): the engine's drawing {}, the copy {}, the window's drawing {}",
            milliseconds(engine),
            milliseconds(copy),
            milliseconds(window)
        );
        for (cost, name) in [
            (engine, "the engine's drawing"),
            (copy, "the copy"),
            (window, "the window's drawing"),
        ] {
            if let Some(cost) = cost &&
                part == Part::Scroll &&
                dearest.is_none_or(|(most, ..)| cost > most)
            {
                dearest = Some((cost, name, part));
            }
        }
    }
    match dearest {
        Some((cost, name, _)) => {
            let _ = writeln!(
                out,
                "costs most while scrolling: {name} ({})",
                milliseconds(Some(cost))
            );
        },
        None => {
            let _ = writeln!(out, "the page did not move under the wheel");
        },
    }
    // Without any picture it is said above that the page did not move.
    let scrolled = &record.parts[Part::Scroll as usize];
    if scrolled.stood_still && !scrolled.pictures.is_empty() {
        let _ = writeln!(
            out,
            "the page stood still at its end for a while: the pictures a second are too low, \
             and the times between two pictures too long"
        );
    }
    if facts.uses_page {
        match record.loaded {
            Some(after) => {
                let _ = writeln!(
                    out,
                    "the page had loaded after {}",
                    milliseconds(Some(after))
                );
            },
            None => {
                let _ = writeln!(out, "the page did not load in time");
            },
        }
        for (used, name) in record
            .used
            .iter()
            .zip(["typing in the page", "the page's menu"])
        {
            if used.found {
                let _ = writeln!(
                    out,
                    "{name}: {} answers, median {}, longest {}",
                    used.answers.len(),
                    milliseconds(percentile(&used.answers, 50)),
                    milliseconds(percentile(&used.answers, 100))
                );
            } else {
                let _ = writeln!(out, "{name}: nothing to use was found");
            }
        }
    }
    let _ = writeln!(out, "=== to here ===");
    out
}

/// The page that is scrolled when no address is given: much text and many boxes, and far longer
/// than a window is high.
pub fn page() -> String {
    let mut page = String::from(
        "<!doctype html><meta charset=\"utf-8\"><title>Smoothness</title>\
         <style>body{margin:24px;font:16px sans-serif;background:#fff;color:#222}\
         div{display:flex;gap:16px;margin:0 0 16px}\
         span{width:120px;height:80px;border-radius:12px;flex:none}\
         p{margin:0;line-height:1.5}</style>",
    );
    for row in 0..ROWS {
        let _ = write!(
            page,
            "<div><span style=\"background:hsl({},70%,55%)\"></span><p>Row {row}. A browser \
             shows a page of text and pictures, and a person moves through it with the wheel. \
             Each step of the wheel should be on the screen before the next one comes.</p></div>",
            row * 37 % 360
        );
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn a_percentile_is_the_nearest_rank() {
        let values: Vec<_> = (1..=200).rev().map(ms).collect();
        assert_eq!(percentile(&values, 50), Some(ms(100)));
        assert_eq!(percentile(&values, 99), Some(ms(198)));
        assert_eq!(percentile(&[ms(7)], 99), Some(ms(7)));
        assert_eq!(percentile(&[ms(9), ms(1), ms(5)], 50), Some(ms(5)));
        assert_eq!(percentile(&[], 50), None);
    }

    /// The figures of a part, worked out by hand: five pictures in two seconds, one of them
    /// late.
    #[test]
    fn the_figures_of_a_part() {
        let mut record = Recorder::default();
        record.begin(Part::Scroll, ms(1000));
        for (input, picture) in [
            (1000, 1010),
            (1100, 1120),
            (1200, 1230),
            (1300, 1340),
            (2500, 2550),
        ] {
            record.input(ms(input));
            record.page(ms(4), ms(2));
            record.picture(ms(picture));
        }
        record.window(ms(5));
        record.end(ms(3000));
        // A dearer picture in another part is not one of the scrolling.
        record.begin(Part::Menu, ms(4000));
        record.window(ms(50));
        record.end(ms(5000));
        let report = report(&Facts::default(), &record);
        let scroll = report.split("opening and closing a tab").next().unwrap();
        assert!(
            scroll.contains("scrolling with the wheel, 2.0 s:"),
            "{scroll}"
        );
        assert!(scroll.contains("pictures shown a second: 2.5"), "{scroll}");
        // Between: 110, 110, 110, 1210.
        assert!(
            scroll.contains("median 110.0 ms, slowest 1% 1210.0 ms"),
            "{scroll}"
        );
        // Input to drawing: 10, 20, 30, 40, 50; and 5 for the window's drawing.
        assert!(
            scroll.contains("picture of it: median 35.0 ms, slowest 1% 55.0 ms"),
            "{scroll}"
        );
        assert!(
            scroll.contains(
                "the engine's drawing 4.0 ms, the copy 2.0 ms, the window's drawing 5.0 ms"
            )
        );
        assert!(report.contains("costs most while scrolling: the window's drawing (5.0 ms)"));
    }

    /// Where the time goes: what starts the pictures, what draws the window, what the screen
    /// showed twice and how late the engine began.
    #[test]
    fn the_report_says_what_times_the_pictures() {
        let mut record = Recorder::default();
        record.begin(Part::Scroll, ms(0));
        // At 100 a second: on time, one picture missed, three missed, and one that is only a
        // little late (1.4 pictures), which is none missed.
        for (picture, late) in [(10, 1), (20, 2), (40, 9), (80, 3), (94, 2)] {
            record.after_the_clock(Some(ms(late)));
            record.picture(ms(picture));
        }
        record.after_the_clock(None);
        record.end(ms(100));
        let facts = Facts {
            refresh: Some(100),
            by_the_screen: true,
            window_drawer: Some(Drawer::Card),
            ..Facts::default()
        };
        let text = report(&facts, &record);
        assert!(
            text.contains("the pictures are started by: the screen itself"),
            "{text}"
        );
        assert!(text.contains("the window is drawn by: wgpu"), "{text}");
        assert!(
            text.contains("pictures of the screen with no new one: 4"),
            "{text}"
        );
        assert!(
            text.contains("to the engine's drawing: median 2.0 ms, slowest 1% 9.0 ms"),
            "{text}"
        );

        let facts = Facts {
            window_drawer: Some(Drawer::Processor),
            ..Facts::default()
        };
        let text = report(&facts, &record);
        assert!(
            text.contains("started by: a timer of the program"),
            "{text}"
        );
        assert!(
            text.contains("the window is drawn by: the processor"),
            "{text}"
        );
        assert!(!text.contains("with no new one"), "{text}");
    }

    #[test]
    fn a_step_of_the_wheel_is_shown_only_by_a_new_picture_of_the_page() {
        let mut record = Recorder::default();
        record.begin(Part::Scroll, ms(0));
        record.input(ms(10));
        // The window draws, but the page in it is the one from before.
        record.picture(ms(20));
        assert!(record.waiting());
        record.page(ms(1), ms(1));
        record.input(ms(25));
        record.picture(ms(30));
        // The second step came after the engine's picture was taken: it still waits.
        assert_eq!(record.parts[0].answers, [ms(20)]);
        assert!(record.waiting());

        record.begin(Part::Menu, ms(100));
        record.input(ms(100));
        record.picture(ms(103));
        assert_eq!(record.parts[2].answers, [ms(3)]);
        assert!(!record.waiting());
    }

    #[test]
    fn what_happens_between_the_parts_is_not_counted() {
        let mut record = Recorder::default();
        record.page(ms(1), ms(1));
        record.picture(ms(1));
        record.window(ms(1));
        assert!(!record.page_moved());
        assert!(report(&Facts::default(), &record).contains("the page did not move"));
    }

    /// Runs the script with a clock of 10 ms and a window that answers every input at once.
    fn run(loaded_at: u64) -> (Vec<(Duration, Do)>, Recorder) {
        let mut script = Script::default();
        let mut record = Recorder::default();
        let mut done = Vec::new();
        for step in 0..10_000u64 {
            let now = ms(step * 10);
            let action = script.tick(now, now >= ms(loaded_at), &mut record);
            if let Some(action) = action {
                done.push((now, action));
                if action == Do::Finish {
                    break;
                }
                record.page(ms(1), ms(1));
                record.picture(now + ms(1));
            }
        }
        (done, record)
    }

    #[test]
    fn the_script_scrolls_ten_seconds_then_a_tab_and_the_menu() {
        let (done, record) = run(1000);
        assert_eq!(done[0].0, ms(1500), "after the load and a rest");
        let wheel: Vec<_> = done
            .iter()
            .filter(|(_, action)| matches!(action, Do::Wheel { .. }))
            .collect();
        assert_eq!(wheel.len(), 1000);
        // Two seconds down, two up.
        assert_eq!(wheel[199].1, Do::Wheel { down: true });
        assert_eq!(wheel[200].1, Do::Wheel { down: false });
        assert_eq!(wheel[400].1, Do::Wheel { down: true });
        let count = |wanted: Do| done.iter().filter(|(_, action)| *action == wanted).count();
        assert_eq!(count(Do::OpenTab), 20);
        assert_eq!(count(Do::CloseTab), 20);
        assert_eq!(count(Do::OpenMenu), 20);
        assert_eq!(count(Do::CloseMenu), 20);
        assert_eq!(done.last().unwrap().1, Do::Finish);
        assert_eq!(record.parts[0].pictures.len(), 1000);
        assert_eq!(record.parts[1].answers.len(), 40);
    }

    /// A page that ends some steps of the wheel after each turn: the steps after that are not
    /// timed against the first picture after the next turn, and the report says so.
    #[test]
    fn a_step_at_the_end_of_the_page_is_not_timed() {
        let scroll = |steps: u64| {
            let mut script = Script::default();
            let mut record = Recorder::default();
            let mut given = 0;
            let mut way = true;
            for step in 0..2000u64 {
                let now = ms(step * 10);
                if let Some(Do::Wheel { down }) = script.tick(now, true, &mut record) {
                    given = if down == way { given + 1 } else { 1 };
                    way = down;
                    if given <= steps {
                        record.page(ms(1), ms(1));
                        record.picture(now + ms(1));
                    }
                }
            }
            record
        };

        // Half a second of movement, then the page stands until the turn.
        let record = scroll(50);
        assert_eq!(record.parts[0].answers, [ms(1); 250]);
        assert!(report(&Facts::default(), &record).contains("stood still at its end"));

        // It moves to the turn, or stops just before it, as a slow window seems to.
        for steps in [200, 180] {
            let record = scroll(steps);
            assert_eq!(record.parts[0].answers.iter().max(), Some(&ms(1)));
            assert!(!report(&Facts::default(), &record).contains("stood still"));
        }
    }

    /// The page is used after the window, one input at a time: each waits for the answer.
    #[test]
    fn a_page_that_is_used_is_typed_into_and_its_menu_is_looked_for() {
        let mut script = Script::using_the_page();
        let mut record = Recorder::default();
        let mut done = Vec::new();
        for step in 0..10_000u64 {
            let now = ms(step * 10);
            match script.tick(now, true, &mut record) {
                Some(Do::Finish) => break,
                // No menu button on this page.
                Some(Do::Find(what)) => record.answered(now + ms(1), what == Use::Typing),
                Some(action @ Do::Use(_)) => {
                    done.push(action);
                    // Nothing more is asked for until this is answered.
                    assert_eq!(script.tick(now + ms(1), true, &mut record), None);
                    record.answered(now + ms(3), true);
                },
                Some(_) => {
                    record.page(ms(1), ms(1));
                    record.picture(now + ms(1));
                },
                None => {},
            }
        }
        assert_eq!(done, [Do::Use(Use::Typing); LETTERS]);
        let facts = Facts {
            uses_page: true,
            ..Facts::default()
        };
        let text = report(&facts, &record);
        assert!(text.contains("the page had loaded after 0.0 ms"), "{text}");
        assert!(
            text.contains("typing in the page: 29 answers, median 3.0 ms, longest 3.0 ms"),
            "{text}"
        );
        assert!(
            text.contains("the page's menu: nothing to use was found"),
            "{text}"
        );
        assert!(!report(&Facts::default(), &record).contains("typing in the page"));
    }

    #[test]
    fn a_page_that_does_not_answer_is_not_waited_for_without_end() {
        let mut script = Script::using_the_page();
        let mut record = Recorder::default();
        let mut finished = false;
        for step in 0..100_000u64 {
            match script.tick(ms(step * 10), true, &mut record) {
                Some(Do::Finish) => {
                    finished = true;
                    break;
                },
                Some(Do::Find(_)) => record.answered(ms(step * 10), true),
                _ => {},
            }
        }
        assert!(finished);
        assert_eq!(record.used[0].answers, [PAGE_LIMIT; LETTERS]);
    }

    #[test]
    fn a_page_that_never_loads_does_not_stop_the_run() {
        let (done, _) = run(1_000_000);
        assert_eq!(done[0].0, ms(30_500));
    }

    /// A window that shows nothing: each opening is waited for a second, the part ends after
    /// ten, and nothing is left open.
    #[test]
    fn a_window_that_does_not_answer_is_not_waited_for_without_end() {
        let mut script = Script::default();
        let mut record = Recorder::default();
        let mut tabs = Vec::new();
        for step in 0..6000u64 {
            let now = ms(step * 10);
            match script.tick(now, true, &mut record) {
                Some(Do::OpenTab) => tabs.push((now, true)),
                Some(Do::CloseTab) => tabs.push((now, false)),
                _ => {},
            }
        }
        assert_eq!(tabs.len(), 10);
        assert_eq!(tabs[1].0 - tabs[0].0, ms(1000));
        assert!(!tabs.last().unwrap().1);
    }

    #[test]
    fn the_report_says_what_draws() {
        let facts = Facts {
            renderer: Some("llvmpipe (LLVM 19.1, 256 bits)".to_string()),
            window: (1100, 800),
            page: (1100, 730),
            refresh: Some(144),
            window_drawer: Some(Drawer::Card),
            ..Facts::default()
        };
        let text = report(&facts, &Recorder::default());
        assert!(text.contains("the window is drawn by: wgpu"), "{text}");
        assert!(text.contains("the page is drawn by: the processor (llvmpipe"));
        assert!(text.contains("window: 1100x800 pixels, the page in it 1100x730"));
        assert!(text.contains("screen: 144 pictures a second"));
        let facts = Facts {
            renderer: Some("NVIDIA GeForce RTX 3060".to_string()),
            window_drawer: Some(Drawer::Processor),
            ..Facts::default()
        };
        let text = report(&facts, &Recorder::default());
        assert!(text.contains("drawn by: the graphics card (NVIDIA GeForce RTX 3060)"));
        assert!(text.contains("refresh rate not known"));
        assert!(
            text.contains("the window is drawn by: the processor"),
            "{text}"
        );
    }

    /// The line about the window, where `wgpu` draws it with `adapter`.
    fn window_line(name: &str, stand_in: bool) -> String {
        let facts = Facts {
            window_drawer: Some(Drawer::Card),
            window_adapter: Some(Adapter {
                name: name.to_string(),
                stand_in,
            }),
            ..Facts::default()
        };
        let text = report(&facts, &Recorder::default());
        let line = text
            .lines()
            .find(|line| line.starts_with("the window is drawn by: "));
        line.unwrap_or_default().to_string()
    }

    #[test]
    fn the_report_says_whether_the_pages_are_on_the_window_s_adapter() {
        let facts = Facts {
            adapters: Some("the same as the window's".to_string()),
            ..Facts::default()
        };
        let text = report(&facts, &Recorder::default());
        assert!(
            text.contains("the pages' graphics adapter: the same as the window's\n"),
            "{text}"
        );
        let text = report(&Facts::default(), &Recorder::default());
        assert!(!text.contains("the pages' graphics adapter"), "{text}");
    }

    #[test]
    fn the_report_says_how_the_picture_reaches_the_window() {
        let facts = Facts {
            picture: Some("shared on the graphics card".to_string()),
            ..Facts::default()
        };
        let text = report(&facts, &Recorder::default());
        assert!(
            text.contains("the page's picture reaches the window: shared on the graphics card\n"),
            "{text}"
        );
    }

    #[test]
    fn the_report_names_the_graphics_card() {
        assert_eq!(
            window_line("NVIDIA GeForce RTX 3060", false),
            "the window is drawn by: the graphics card (NVIDIA GeForce RTX 3060)"
        );
    }

    #[test]
    fn the_report_names_the_stand_in() {
        assert_eq!(
            window_line("Microsoft Basic Render Driver", true),
            "the window is drawn by: the system's stand-in (Microsoft Basic Render Driver)"
        );
    }

    #[test]
    fn an_adapter_with_no_name_is_not_named() {
        for stand_in in [false, true] {
            assert_eq!(
                window_line("", stand_in),
                "the window is drawn by: wgpu (the graphics card, or the system's stand-in \
                 for one)"
            );
        }
    }
}
