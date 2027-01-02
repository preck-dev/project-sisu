// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The graphics drivers with which the card draws pages by default (issue #1736, for #1416):
//! the list, how a driver is compared with it, and which way the pages are drawn. With any
//! driver that is not on the list they are drawn in software, unless `--card-for-pages` is
//! given. A driver on the list is not taken either when the person turned the card off in
//! Settings, when the program ended last time while the card drew (`card_mark.rs`), or with
//! `--sandbox`. Content processes without the lockdown do not hold it back (issue #2646).
//! Nothing here asks a driver anything.

use std::fmt;

/// **The list.** It starts empty: no driver has passed a trial yet.
///
/// A line is added only for a driver that was tried on a real computer, and has a comment
/// above it that says where: the computer's card, the system and its version, the driver's
/// version, what was tried and when. `lowest` is the oldest version that the line takes, in the
/// parts that the system writes: on Windows the four numbers of the driver's version
/// (`31.0.101.2111`), on Linux Mesa's version for Intel's and AMD's cards and the version of
/// NVIDIA's own driver for NVIDIA's.
///
/// ```text
/// // Intel UHD 620, Windows 11 23H2, driver 31.0.101.2111: scrolling and sleep, <date>.
/// Entry { system: System::Windows, maker: Maker::Intel, lowest: &[31, 0, 101, 2111] },
/// ```
pub const TRIED: &[Entry] = &[];

/// A system that the list can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Linux,
    Windows,
}

impl System {
    /// The system that the program runs on, if the list can name it.
    pub fn this() -> Option<System> {
        match std::env::consts::OS {
            "linux" => Some(System::Linux),
            "windows" => Some(System::Windows),
            _ => None,
        }
    }
}

/// Who made a driver that the list can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    /// On Linux: Mesa's driver for AMD's cards.
    Amd,
    /// On Linux: Mesa's driver for Intel's cards.
    Intel,
    /// On Linux: NVIDIA's own driver, not Mesa's for NVIDIA's cards, whose versions are
    /// Mesa's.
    Nvidia,
    Qualcomm,
}

impl Maker {
    fn name(self) -> &'static str {
        match self {
            Maker::Amd => "AMD",
            Maker::Intel => "Intel",
            Maker::Nvidia => "NVIDIA",
            Maker::Qualcomm => "Qualcomm",
        }
    }
}

/// One line of [`TRIED`].
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub system: System,
    pub maker: Maker,
    /// The oldest version that was tried.
    pub lowest: &'static [u32],
}

/// The graphics driver that the engine would draw with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Driver {
    /// `None`: not one that the list can name.
    pub maker: Option<Maker>,
    /// What the system says of the maker.
    pub maker_name: String,
    /// The version's numbers; empty where none was found.
    pub version: Vec<u32>,
    /// It draws on the processor: WARP, llvmpipe and their like.
    pub stand_in: bool,
}

impl Driver {
    /// From what Windows says of the adapter: the maker's PCI number and the four parts of the
    /// driver's version. `renderer` is OpenGL's name of what draws.
    pub fn of_windows(vendor_id: u32, version: [u16; 4], renderer: &str) -> Driver {
        let (maker, maker_name) = match vendor_id {
            0x1002 | 0x1022 => (Some(Maker::Amd), "AMD".to_string()),
            0x8086 => (Some(Maker::Intel), "Intel".to_string()),
            0x10de => (Some(Maker::Nvidia), "NVIDIA".to_string()),
            0x5143 | 0x4d4f_4351 => (Some(Maker::Qualcomm), "Qualcomm".to_string()),
            0x1414 => (None, "Microsoft".to_string()),
            other => (None, format!("PCI vendor {other:#06x}")),
        };
        Driver {
            maker,
            maker_name,
            version: version.iter().map(|part| u32::from(*part)).collect(),
            // Microsoft's adapters are WARP and the basic display driver.
            stand_in: vendor_id == 0x1414 || is_the_processor(renderer),
        }
    }

    /// From OpenGL's three names on Linux. Only Mesa's drivers for Intel's and AMD's cards
    /// and NVIDIA's own driver are named: a layer over another driver, a virtual machine's
    /// card and Mesa's driver for NVIDIA's cards are not.
    pub fn of_gl(vendor: &str, renderer: &str, version: &str) -> Driver {
        let said = format!("{vendor} {renderer}").to_ascii_lowercase();
        let layered = ["zink", "d3d12", "virgl", "svga3d", "venus"]
            .iter()
            .any(|name| said.contains(name));
        let (maker, after) = if version.contains("Mesa ") {
            let maker = if said.contains("intel") {
                Some(Maker::Intel)
            } else if said.contains("amd") || said.contains("radeon") {
                Some(Maker::Amd)
            } else {
                None
            };
            (maker, "Mesa ")
        } else {
            (
                vendor.starts_with("NVIDIA").then_some(Maker::Nvidia),
                "NVIDIA ",
            )
        };
        let stand_in = is_the_processor(renderer);
        Driver {
            maker: maker.filter(|_| !layered && !stand_in),
            maker_name: vendor.to_string(),
            version: version
                .split_once(after)
                .map_or_else(Vec::new, |(_, rest)| numbers(rest)),
            stand_in,
        }
    }

    /// The version as it is written.
    pub fn version_text(&self) -> String {
        if self.version.is_empty() {
            return "not known".to_string();
        }
        dotted(&self.version)
    }
}

/// Whether OpenGL's name of what draws is one of the processor's.
pub fn is_the_processor(renderer: &str) -> bool {
    let renderer = renderer.to_ascii_lowercase();
    [
        "llvmpipe",
        "softpipe",
        "swiftshader",
        "swrast",
        "basic render",
        "software",
    ]
    .iter()
    .any(|name| renderer.contains(name))
}

/// The numbers with points between them that `text` begins with.
fn numbers(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
        .unwrap_or_default()
        .split('.')
        .map_while(|part| part.parse().ok())
        .collect()
}

fn dotted(version: &[u32]) -> String {
    let parts: Vec<String> = version.iter().map(u32::to_string).collect();
    parts.join(".")
}

/// Whether `version` is `lowest` or newer. A part that is not written counts as 0.
fn at_least(version: &[u32], lowest: &[u32]) -> bool {
    let part = |of: &[u32], index| of.get(index).copied().unwrap_or(0);
    (0..version.len().max(lowest.len()))
        .map(|index| part(version, index).cmp(&part(lowest, index)))
        .find(|order| order.is_ne())
        .is_none_or(|order| order.is_gt())
}

/// Whether `driver` is on `list` for `system`, with the reason.
pub fn compare(list: &[Entry], system: Option<System>, driver: &Driver) -> Result<String, String> {
    let named = format!("{} {}", driver.maker_name, driver.version_text());
    if driver.stand_in {
        return Err(format!("{named} is a stand-in that runs on the processor"));
    }
    let Some(maker) = driver.maker else {
        return Err(format!("{named} is from a maker that is not known"));
    };
    let lowest = list
        .iter()
        .filter(|entry| Some(entry.system) == system && entry.maker == maker)
        .map(|entry| entry.lowest)
        .reduce(|a, b| if at_least(a, b) { b } else { a });
    let maker = maker.name();
    match lowest {
        None => Err(format!(
            "no driver of {maker} is on the list of those tried"
        )),
        Some(_) if driver.version.is_empty() => {
            Err(format!("the version of {maker}'s driver is not known"))
        },
        Some(lowest) if !at_least(&driver.version, lowest) => Err(format!(
            "{maker} {} is older than {}, the oldest that was tried",
            driver.version_text(),
            dotted(lowest)
        )),
        Some(_) => Ok(format!(
            "{maker} {} is on the list of those tried",
            driver.version_text()
        )),
    }
}

/// What is known of the driver when the decision is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// It was not asked: there was no need.
    Not,
    /// No context could be made on the card.
    Failed,
    Driver(Driver),
}

/// What this start was asked for, and what it found, that says whether the card may draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asks {
    /// `--software`.
    pub software: bool,
    /// `--card-for-pages`: the card, whatever the list and the three below say.
    pub card_for_pages: bool,
    /// The setting `appearance.graphics_card` is off.
    pub turned_off: bool,
    /// The program ended last time while the card drew the pages.
    pub ended_early: bool,
    /// It has ended so more than once with this driver (`card_start.rs`).
    pub ended_often: bool,
    /// `--sandbox`: the card's driver would run in the first process, which the lockdown of
    /// content processes does not cover, so the card is not taken by itself. Content processes
    /// without the lockdown do not count: the driver runs there either way.
    pub sandbox: bool,
}

impl Asks {
    /// Why the card is not taken by itself, if something says so. `switch_helps`: without the
    /// count of ends the list could give the card to this driver.
    fn holds_back(self, switch_helps: bool) -> Option<&'static str> {
        if self.turned_off {
            Some("the graphics card is turned off in Settings")
        } else if self.ended_often && switch_helps && !self.sandbox {
            // The switch is advised only where it can bring the card back.
            Some(
                "the browser ended more than once while the card drew them; turn \"Draw pages \
                 with the graphics card\" off and on in Settings to try again",
            )
        } else if self.ended_often {
            Some("the browser ended more than once while the card drew them")
        } else if self.ended_early {
            Some("the browser ended last time while the card drew them")
        } else if self.sandbox {
            Some("with --sandbox the card is not taken by itself")
        } else {
            None
        }
    }
}

/// Whether the driver has to be asked before the decision, or for the report that names it
/// (`report`). `--software` never loads the card's driver. `probe_first` says that this system
/// can only try the card before the display is initialised (Linux).
pub fn needs_asking(
    list: &[Entry],
    system: Option<System>,
    asks: Asks,
    report: bool,
    probe_first: bool,
) -> bool {
    if asks.software {
        return false;
    }
    if report {
        return true;
    }
    if asks.card_for_pages {
        return probe_first;
    }
    let listed = has_a_line(list, system);
    listed && asks.holds_back(listed).is_none()
}

fn has_a_line(list: &[Entry], system: Option<System>) -> bool {
    list.iter().any(|entry| Some(entry.system) == system)
}

/// Which way the pages are drawn, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    pub card: bool,
    /// The card is taken because the driver is on the list, not because it was asked for.
    pub by_the_list: bool,
    pub why: String,
}

pub fn decide(list: &[Entry], system: Option<System>, asks: Asks, asked: &Asked) -> Way {
    let way = |card, why: &str| Way {
        card,
        by_the_list: false,
        why: why.to_string(),
    };
    if asks.software {
        return way(false, "--software was given");
    }
    // A driver that the list does not take stays without the card, whatever the switch does.
    let switch_helps = match asked {
        Asked::Driver(driver) => compare(list, system, driver).is_ok(),
        Asked::Not | Asked::Failed => has_a_line(list, system),
    };
    if let Some(why) = asks.holds_back(switch_helps) &&
        !asks.card_for_pages
    {
        return way(false, why);
    }
    match (asks.card_for_pages, asked) {
        (true, Asked::Failed) => way(
            false,
            "--card-for-pages was given, but the card cannot be had",
        ),
        (true, _) => way(true, "--card-for-pages was given"),
        (false, Asked::Not) => way(
            false,
            "no driver for this system is on the list of those tried",
        ),
        (false, Asked::Failed) => way(false, "the card cannot be had"),
        (false, Asked::Driver(driver)) => match compare(list, system, driver) {
            Ok(why) => Way {
                card: true,
                by_the_list: true,
                why,
            },
            Err(why) => way(false, &why),
        },
    }
}

impl fmt::Display for Way {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let how = if self.card {
            "on the card"
        } else {
            "in software"
        };
        write!(f, "the pages are drawn {how}: {}", self.why)
    }
}

/// The lines of the report of `--check-smooth`.
pub fn report_lines(asked: &Asked, way: &Way) -> String {
    let (maker, version) = match asked {
        Asked::Driver(driver) => (driver.maker_name.clone(), driver.version_text()),
        Asked::Not => ("not asked".to_string(), "not asked".to_string()),
        Asked::Failed => ("not known".to_string(), "not known".to_string()),
    };
    format!("graphics driver: maker {maker}, version {version}\ndecision: {way}")
}

static DECIDED: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Keeps the lines of [`report_lines`] for the report.
pub fn keep(lines: String) {
    let _ = DECIDED.set(lines);
}

/// What [`keep`] was given.
pub fn kept() -> Option<String> {
    DECIDED.get().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &[Entry] = &[
        Entry {
            system: System::Windows,
            maker: Maker::Intel,
            lowest: &[31, 0, 101, 2111],
        },
        Entry {
            system: System::Linux,
            maker: Maker::Amd,
            lowest: &[24, 0],
        },
    ];

    fn intel(version: [u16; 4]) -> Driver {
        Driver::of_windows(0x8086, version, "ANGLE (Intel)")
    }

    fn on_windows(driver: &Driver) -> bool {
        compare(LIST, Some(System::Windows), driver).is_ok()
    }

    #[test]
    fn the_same_and_a_newer_version_are_taken_and_an_older_one_is_not() {
        assert!(on_windows(&intel([31, 0, 101, 2111])));
        assert!(on_windows(&intel([31, 0, 101, 3000])));
        assert!(on_windows(&intel([32, 0, 0, 0])));
        assert!(!on_windows(&intel([31, 0, 101, 2110])));
        assert!(!on_windows(&intel([30, 9, 999, 9999])));
        assert!(at_least(&[24], &[24, 0]));
        assert!(at_least(&[24, 0, 1], &[24]));
        assert!(!at_least(&[24], &[24, 1]));
    }

    #[test]
    fn a_maker_or_system_that_is_not_on_the_list_is_not_taken() {
        let unknown = Driver::of_windows(0x1234, [99, 0, 0, 0], "ANGLE");
        assert!(!on_windows(&unknown));
        let nvidia = Driver::of_windows(0x10de, [99, 0, 0, 0], "ANGLE");
        assert!(!on_windows(&nvidia));
        assert!(compare(LIST, Some(System::Linux), &intel([99, 0, 0, 0])).is_err());
        assert!(compare(LIST, None, &intel([99, 0, 0, 0])).is_err());
    }

    #[test]
    fn a_stand_in_is_not_taken() {
        let warp = Driver::of_windows(0x1414, [99, 0, 0, 0], "ANGLE (Microsoft)");
        assert!(warp.stand_in);
        assert!(!on_windows(&warp));
        // Also under a maker that is on the list.
        let renderer = "ANGLE (Microsoft Basic Render Driver)";
        assert!(!on_windows(&Driver::of_windows(
            0x8086,
            [99, 0, 0, 0],
            renderer
        )));
        let llvmpipe = Driver::of_gl("Mesa", "llvmpipe (LLVM 17)", "4.5 Mesa 99.0");
        assert!(llvmpipe.stand_in);
        assert!(compare(LIST, Some(System::Linux), &llvmpipe).is_err());
    }

    #[test]
    fn linux_names_the_maker_and_the_drivers_version() {
        let amd = Driver::of_gl(
            "AMD",
            "AMD Radeon RX 6600 (radeonsi)",
            "4.6 (Core Profile) Mesa 24.0.9-0ubuntu0.3",
        );
        assert_eq!(
            (amd.maker, amd.version.clone()),
            (Some(Maker::Amd), vec![24, 0, 9])
        );
        assert!(compare(LIST, Some(System::Linux), &amd).is_ok());
        let intel = Driver::of_gl(
            "Intel",
            "Mesa Intel(R) UHD Graphics 620",
            "OpenGL ES 3.2 Mesa 23.2.1",
        );
        assert_eq!(
            (intel.maker, intel.version),
            (Some(Maker::Intel), vec![23, 2, 1])
        );
        let nvidia = Driver::of_gl(
            "NVIDIA Corporation",
            "NVIDIA GeForce RTX 3060/PCIe/SSE2",
            "4.6.0 NVIDIA 550.54.14",
        );
        assert_eq!(
            (nvidia.maker, nvidia.version),
            (Some(Maker::Nvidia), vec![550, 54, 14])
        );
    }

    #[test]
    fn layers_virtual_cards_and_mesa_for_nvidia_are_not_named() {
        for (vendor, renderer) in [
            ("Mesa", "zink Vulkan 1.3 (AMD Radeon (RADV))"),
            ("Mesa", "virgl (AMD Radeon)"),
            ("Microsoft Corporation", "D3D12 (Intel(R) UHD Graphics)"),
            ("Mesa", "NV137"),
        ] {
            let driver = Driver::of_gl(vendor, renderer, "4.6 Mesa 99.0");
            assert_eq!(driver.maker, None, "{renderer}");
        }
    }

    #[test]
    fn the_option_takes_the_card_with_any_driver_and_software_never() {
        let system = Some(System::Windows);
        let old = Asked::Driver(intel([1, 0, 0, 0]));
        let tried = Asked::Driver(intel([31, 0, 101, 2111]));
        let way = |software, card_for_pages, asked: &Asked| {
            let asks = Asks {
                software,
                card_for_pages,
                ..Asks::default()
            };
            let way = decide(LIST, system, asks, asked);
            (way.card, way.by_the_list)
        };
        assert_eq!(way(false, false, &old), (false, false));
        assert_eq!(way(false, false, &tried), (true, true));
        assert_eq!(way(false, false, &Asked::Not), (false, false));
        assert_eq!(way(false, false, &Asked::Failed), (false, false));
        assert_eq!(way(false, true, &old), (true, false));
        assert_eq!(way(false, true, &Asked::Not), (true, false));
        assert_eq!(way(false, true, &Asked::Failed), (false, false));
        assert_eq!(way(true, false, &tried), (false, false));
        assert_eq!(way(true, true, &tried), (false, false));
    }

    /// The three that keep a listed driver from being taken by itself.
    fn held_back() -> [(Asks, &'static str); 4] {
        let none = Asks::default();
        [
            (
                Asks {
                    turned_off: true,
                    ..none
                },
                "Settings",
            ),
            (
                Asks {
                    ended_early: true,
                    ..none
                },
                "ended last time",
            ),
            (
                Asks {
                    ended_often: true,
                    ..none
                },
                "more than once",
            ),
            (
                Asks {
                    sandbox: true,
                    ..none
                },
                "--sandbox",
            ),
        ]
    }

    #[test]
    fn a_listed_driver_is_not_taken_where_something_holds_the_card_back() {
        let system = Some(System::Windows);
        let tried = Asked::Driver(intel([31, 0, 101, 2111]));
        for (asks, words) in held_back() {
            let way = decide(LIST, system, asks, &tried);
            assert!(!way.card && !way.by_the_list, "{words}");
            assert!(way.why.contains(words), "{}", way.why);
            // Nothing is loaded for a card that is not going to be taken.
            assert!(!needs_asking(LIST, system, asks, false, false), "{words}");
            // The option is the person's word of this start.
            let by_hand = Asks {
                card_for_pages: true,
                ..asks
            };
            assert!(decide(LIST, system, by_hand, &tried).card, "{words}");
            assert!(needs_asking(LIST, system, by_hand, false, true), "{words}");
        }
    }

    #[test]
    fn the_switch_is_advised_only_where_it_brings_the_card_back() {
        let system = Some(System::Windows);
        let often = Asks {
            ended_often: true,
            ..Asks::default()
        };
        let sandbox = Asks {
            sandbox: true,
            ..often
        };
        for (list, asks, advised) in [
            (LIST, often, true),
            (TRIED, often, false),
            (LIST, sandbox, false),
        ] {
            let why = decide(list, system, asks, &Asked::Not).why;
            assert!(why.contains("more than once"), "{why}");
            assert_eq!(why.contains("Settings"), advised, "{why}");
        }
        // A listed maker, but a version that the list does not take: the switch changes nothing.
        for (version, advised) in [([31, 0, 101, 2110], false), ([31, 0, 101, 2111], true)] {
            let why = decide(LIST, system, often, &Asked::Driver(intel(version))).why;
            assert!(why.contains("more than once"), "{why}");
            assert_eq!(why.contains("Settings"), advised, "{why}");
        }
    }

    #[test]
    fn the_driver_is_asked_only_where_the_answer_is_needed() {
        let windows = Some(System::Windows);
        let none = Asks::default();
        let by_hand = Asks {
            card_for_pages: true,
            ..none
        };
        let software = Asks {
            software: true,
            ..none
        };
        // The list as it is: nothing is loaded at a normal start.
        assert!(!needs_asking(TRIED, windows, none, false, false));
        assert!(needs_asking(LIST, windows, none, false, false));
        assert!(needs_asking(TRIED, windows, none, true, false));
        assert!(needs_asking(TRIED, windows, by_hand, false, true));
        assert!(!needs_asking(TRIED, windows, by_hand, false, false));
        assert!(!needs_asking(LIST, windows, software, true, true));
    }

    #[test]
    fn the_report_names_the_maker_the_version_and_the_decision() {
        let asked = Asked::Driver(intel([31, 0, 101, 2000]));
        let way = decide(LIST, Some(System::Windows), Asks::default(), &asked);
        assert_eq!(
            report_lines(&asked, &way),
            "graphics driver: maker Intel, version 31.0.101.2000\ndecision: the pages are \
             drawn in software: Intel 31.0.101.2000 is older than 31.0.101.2111, the oldest \
             that was tried"
        );
    }
}
