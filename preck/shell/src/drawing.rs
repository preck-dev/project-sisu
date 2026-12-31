// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What draws the window: the graphics card (Iced's `wgpu` renderer), or else the processor
//! (its `tiny-skia` renderer). Issue #1221.
//!
//! Iced tries the first and takes the second by itself when the first cannot start, or finds
//! only the system's stand-in for a card, which runs on the processor and is slower than
//! `tiny-skia` (`third_party/iced_wgpu`; `ICED_BACKEND=wgpu` takes the stand-in). It reads
//! what it is to try from the environment, which is set here before the window starts. A value
//! that a person has set there already is left as it is.

#[cfg(feature = "window")]
use crate::card_list::Asked;
use crate::card_list::{Driver, Way};

/// What the system's graphics settings say about this program on a computer with two cards.
/// Only Windows is asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
    /// Nothing is said: the card that saves power.
    #[default]
    NotSaid,
    /// The card that saves power.
    PowerSaving,
    /// The card that is fast.
    HighPerformance,
}

/// Reads the text that Windows keeps for a program under
/// `HKCU\Software\Microsoft\DirectX\UserGpuPreferences`, such as `GpuPreference=2;`.
pub fn preference_of(text: &str) -> Preference {
    text.split(';')
        .find_map(|part| match part.trim() {
            "GpuPreference=1" => Some(Preference::PowerSaving),
            "GpuPreference=2" => Some(Preference::HighPerformance),
            _ => None,
        })
        .unwrap_or_default()
}

/// The variables to set, with their values. `software` is `--software`, `windows` says which
/// system this is, and `is_set` whether a variable already has a value.
pub fn variables(
    software: bool,
    windows: bool,
    preference: Preference,
    is_set: impl Fn(&str) -> bool,
) -> Vec<(&'static str, &'static str)> {
    // `--software` is the person's choice of today, and counts over the environment.
    if software {
        return vec![("ICED_BACKEND", "tiny-skia")];
    }
    let backends = if windows { "dx12" } else { "vulkan,gl" };
    let power = match preference {
        Preference::HighPerformance => "high",
        Preference::NotSaid | Preference::PowerSaving => "low",
    };
    [("WGPU_BACKEND", backends), ("WGPU_POWER_PREF", power)]
        .into_iter()
        .filter(|(name, _)| !is_set(name))
        .collect()
}

/// What the window says of the graphics adapter that draws the pages on the card (issue
/// #1763). `window` and `pages` are the LUIDs of the two adapters, where they are known;
/// `processor` says that the window is drawn by the processor.
pub fn adapters_note(
    window: Option<(u32, i32)>,
    pages: Option<(u32, i32)>,
    processor: bool,
) -> &'static str {
    match (window, pages) {
        _ if processor => "the window is drawn by the processor",
        (Some(window), Some(pages)) if window == pages => "the same as the window's",
        (Some(_), Some(_)) => {
            "not the one that the window draws on: both go on, and the page's picture is copied"
        },
        _ => "not known to be the window's",
    }
}

/// Whether there is something to say of the window's adapter yet. `has_device` says that the
/// window has a device, which need not have a LUID (one of Vulkan's or GL's has none).
pub fn window_has_answered(window: Option<(u32, i32)>, has_device: bool, processor: bool) -> bool {
    window.is_some() || has_device || processor
}

/// Has the engine take the adapter that the window is going to draw on. Call it before the
/// engine is started, and after [`choose`].
#[cfg(feature = "window")]
pub fn draw_pages_beside_the_window() {
    // Elsewhere adapters have no LUID, and asking would start a driver for nothing.
    if !cfg!(windows) {
        return;
    }
    let asked_by_name = std::env::var("ICED_BACKEND").is_ok_and(|backend| backend == "wgpu");
    let processor = std::env::var("ICED_BACKEND").is_ok_and(|backend| backend == "tiny-skia");
    if !processor {
        servo::SoftwareRenderingContext::draw_beside(iced_wgpu::luid_to_be_taken(asked_by_name));
    }
}

/// The driver of the adapter that the pages would take beside the window, as Windows says it
/// without a context on the card. `None` elsewhere, and where the adapter is not known.
#[cfg(feature = "window")]
pub fn driver_beside_the_window() -> Option<Driver> {
    if !cfg!(windows) {
        return None;
    }
    let asked_by_name = std::env::var("ICED_BACKEND").is_ok_and(|backend| backend == "wgpu");
    if std::env::var("ICED_BACKEND").is_ok_and(|backend| backend == "tiny-skia") {
        return None;
    }
    let luid = iced_wgpu::luid_to_be_taken(asked_by_name)?;
    let (vendor_id, version) = servo::SoftwareRenderingContext::driver_of_adapter(luid)?;
    Some(Driver::of_windows(vendor_id, version, ""))
}

/// Makes what the pages are drawn into on the card, and where that fails, on the processor. The
/// second value says whether it is the card's.
///
/// A panic (surfman asserts on some failures of the driver) is caught and the processor is tried
/// too, but that is not certain to work. surfman does not destroy a context while the thread
/// panics, so the card's half-made one may stay alive (nothing draws into it). And a panic inside
/// the making of the context itself poisons surfman's lock: the processor's attempt then panics
/// as well, and the program ends, as it would without this.
pub fn card_or_processor<T, E: std::fmt::Debug>(
    card: impl FnOnce() -> Result<T, E>,
    processor: impl FnOnce() -> Result<T, E>,
) -> Result<(T, bool), E> {
    let why = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(card)) {
        Ok(Ok(made)) => return Ok((made, true)),
        Ok(Err(error)) => format!("{error:?}"),
        Err(_) => "the driver failed".to_string(),
    };
    eprintln!("preck-shell: the card cannot draw the pages ({why}); the processor draws them");
    processor().map(|made| (made, false))
}

/// Has the pages drawn as `decide` says, which is asked before any display is initialised:
/// where that is not on the card, the software renderer is asked for, which on Linux can be
/// done only then.
pub fn pages_on_the_card(decide: impl FnOnce() -> Way, ask_for_software: impl FnOnce()) -> Way {
    let way = decide();
    if !way.card {
        ask_for_software();
    }
    way
}

/// The argument of the process that only tries the card.
#[cfg(feature = "window")]
const PROBE_ARGUMENT: &str = "--probe-card";

/// Tries the card, says which driver answered and ends, if this program was started to do that
/// ([`ask_driver`]). Call it first in `main`.
#[cfg(feature = "window")]
pub fn run_probe_if_asked() -> Option<std::process::ExitCode> {
    if std::env::args_os().nth(1)? != PROBE_ARGUMENT {
        return None;
    }
    Some(
        match servo::SoftwareRenderingContext::system_adapter_driver(false) {
            Ok(driver) => {
                println!(
                    "{}",
                    probe_answer(&driver.vendor, &driver.renderer, &driver.version)
                );
                std::process::ExitCode::SUCCESS
            },
            Err(error) => {
                eprintln!("preck-shell: no context on the card: {error:?}");
                std::process::ExitCode::FAILURE
            },
        },
    )
}

/// What the process that tries the card writes, and [`driver_of_answer`] reads.
#[cfg(any(feature = "window", test))]
fn probe_answer(vendor: &str, renderer: &str, version: &str) -> String {
    format!("{PROBE_MARK}{vendor}\t{renderer}\t{version}")
}

/// Before the line of the answer, as a driver may write lines of its own.
const PROBE_MARK: &str = "preck-card\t";

/// The driver in what the process that tried the card wrote.
pub fn driver_of_answer(output: &str) -> Option<Driver> {
    let line = output
        .lines()
        .find_map(|line| line.strip_prefix(PROBE_MARK))?;
    let mut parts = line.split('\t');
    Some(Driver::of_gl(parts.next()?, parts.next()?, parts.next()?))
}

/// Whether the card can be tried only in a process of its own, before this one draws. On Linux
/// a display that was initialised for the card stays so, and the software renderer could not
/// be had afterwards. Elsewhere the adapter is chosen when the context is made.
pub const PROBE_FIRST: bool = cfg!(all(unix, not(target_os = "macos")));

/// Which driver the engine would draw with, on the card that saves power or with `fast` the
/// fast one. A driver that fails or hangs in the process of its own takes only that with it.
#[cfg(feature = "window")]
pub fn ask_driver(fast: bool) -> Asked {
    let driver = if PROBE_FIRST {
        probe()
    } else {
        std::panic::catch_unwind(|| {
            let found = servo::SoftwareRenderingContext::system_adapter_driver(fast).ok()?;
            Some(match found.adapter {
                Some((vendor_id, version)) => {
                    Driver::of_windows(vendor_id, version, &found.renderer)
                },
                None => Driver::of_gl(&found.vendor, &found.renderer, &found.version),
            })
        })
        .ok()
        .flatten()
    };
    driver.map_or(Asked::Failed, Asked::Driver)
}

#[cfg(feature = "window")]
fn probe() -> Option<Driver> {
    let mut probe = std::env::current_exe()
        .and_then(|program| {
            std::process::Command::new(program)
                .arg(PROBE_ARGUMENT)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .spawn()
        })
        .ok()?;
    // No thread may be started here, so the time limit is a loop.
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < limit {
        if let Some(status) = probe.try_wait().ok()? {
            // The answer is a few lines, which the pipe holds until here.
            let mut output = Vec::new();
            std::io::Read::read_to_end(&mut probe.stdout.take()?, &mut output).ok()?;
            return driver_of_answer(&String::from_utf8_lossy(&output))
                .filter(|_| status.success());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = probe.kill();
    let _ = probe.wait();
    None
}

/// Whether the system's graphics settings give this program the fast card.
#[cfg(feature = "window")]
pub fn fast_card_preferred() -> bool {
    system_preference() == Preference::HighPerformance
}

/// Has `--stats` hear what becomes of each picture that the card draws of a window.
#[cfg(feature = "window")]
pub fn measure_pictures() {
    use iced_wgpu::Picture;

    use crate::stats::Handed;

    iced_wgpu::measure_pictures(|picture| {
        crate::stats::handed(match picture {
            Picture::HeldBack { .. } => Handed::HeldBack,
            Picture::HandedOver {
                window,
                wait,
                draw,
                hand_over,
                on_screen,
            } => Handed::HandedOver {
                window,
                wait,
                draw,
                hand_over,
                on_screen,
            },
        });
    });
}

/// Sets the environment for the window that is about to start.
///
/// # Safety
///
/// No other thread may be running: this changes the environment of the process.
#[cfg(feature = "window")]
pub unsafe fn choose(software: bool) {
    let variables = variables(software, cfg!(windows), system_preference(), |name| {
        std::env::var_os(name).is_some()
    });
    for (name, value) in variables {
        // SAFETY: the caller says that no other thread is running.
        unsafe { std::env::set_var(name, value) };
    }
    // With a real card on Windows, showing a picture that waits for the screen took two to
    // three of its pictures (issue #2152): no wait there, and the pictures are counted here.
    if cfg!(windows) {
        iced_wgpu::without_waiting(crate::pace::take_picture);
    }
}

#[cfg(all(feature = "window", not(windows)))]
fn system_preference() -> Preference {
    Preference::NotSaid
}

#[cfg(all(feature = "window", windows))]
fn system_preference() -> Preference {
    use std::os::windows::ffi::OsStrExt as _;

    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::{PCWSTR, w};

    let Ok(program) = std::env::current_exe() else {
        return Preference::NotSaid;
    };
    let name: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    let mut value = [0_u16; 128];
    let mut size = std::mem::size_of_val(&value) as u32;
    // SAFETY: `name` ends in a zero, `value` has `size` bytes, and both outlive the call.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\DirectX\\UserGpuPreferences"),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result.is_err() {
        return Preference::NotSaid;
    }
    preference_of(&String::from_utf16_lossy(&value[..size as usize / 2]).replace('\0', ""))
}

/// Which of Iced's two renderers a renderer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    /// `wgpu`: a graphics card, or the system's own stand-in for one.
    Card,
    /// `tiny-skia`, on the processor.
    Processor,
}

impl Drawer {
    /// The line that the window writes once on standard error, which the checks read.
    pub fn line(self) -> &'static str {
        match self {
            Drawer::Card => "preck-shell: the window is drawn with wgpu",
            Drawer::Processor => "preck-shell: the window is drawn by the processor (tiny-skia)",
        }
    }
}

/// What `wgpu` draws with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    /// The name that the system gives it.
    pub name: String,
    /// The system's stand-in for a graphics card, which runs on the processor.
    pub stand_in: bool,
}

#[cfg(feature = "window")]
impl Adapter {
    fn of(name: String, kind: iced_wgpu::wgpu::DeviceType) -> Adapter {
        Adapter {
            name,
            stand_in: kind == iced_wgpu::wgpu::DeviceType::Cpu,
        }
    }
}

/// The adapter that `wgpu` took last, if it has taken one.
#[cfg(feature = "window")]
pub fn adapter() -> Option<Adapter> {
    iced_wgpu::adapter_info().map(|info| Adapter::of(info.name, info.device_type))
}

/// A renderer that can say which it is.
#[cfg(feature = "window")]
pub trait Draws {
    fn drawer(&self) -> Drawer;

    /// Draws the engine's picture that is on the graphics card (issue #1225).
    #[cfg(windows)]
    fn draw_shared(
        &mut self,
        bounds: iced::Rectangle,
        picture: std::sync::Arc<crate::shared_picture::Picture>,
    );
}

#[cfg(feature = "window")]
impl Draws for iced::Renderer {
    fn drawer(&self) -> Drawer {
        match self {
            iced_renderer::fallback::Renderer::Primary(_) => Drawer::Card,
            iced_renderer::fallback::Renderer::Secondary(_) => Drawer::Processor,
        }
    }

    #[cfg(windows)]
    fn draw_shared(
        &mut self,
        bounds: iced::Rectangle,
        picture: std::sync::Arc<crate::shared_picture::Picture>,
    ) {
        iced_wgpu::primitive::Renderer::draw_primitive(
            self,
            bounds,
            crate::shared_picture::Drawing(picture),
        );
    }
}

/// Writes which renderer draws the window, the first time it is called.
#[cfg(feature = "window")]
pub fn say(drawer: Drawer) {
    SAID.get_or_init(|| {
        eprintln!("{}", drawer.line());
        drawer
    });
}

#[cfg(feature = "window")]
static SAID: std::sync::OnceLock<Drawer> = std::sync::OnceLock::new();

/// Which renderer draws the window, once the window has drawn the page.
#[cfg(feature = "window")]
pub fn said() -> Option<Drawer> {
    SAID.get().copied()
}

/// The processor's renderer, for the tests that lay out and draw widgets with no window.
#[cfg(feature = "window")]
pub fn processor_renderer(font: iced::Font, size: iced::Pixels) -> iced::Renderer {
    iced_renderer::fallback::Renderer::Secondary(iced_tiny_skia::Renderer::new(font, size))
}

#[cfg(all(test, feature = "window"))]
mod limits_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: fn(&str) -> bool = |_| false;

    #[test]
    fn a_window_whose_device_has_no_luid_is_still_spoken_of() {
        assert!(!window_has_answered(None, false, false));
        assert!(window_has_answered(None, true, false));
        assert!(window_has_answered(None, false, true));
        assert!(window_has_answered(Some((1, 0)), false, false));
    }

    #[test]
    fn software_asks_for_the_processor_whatever_else_is_said() {
        for windows in [false, true] {
            assert_eq!(
                variables(true, windows, Preference::HighPerformance, |_| true),
                [("ICED_BACKEND", "tiny-skia")]
            );
        }
    }

    #[test]
    fn windows_draws_with_direct3d_12_and_linux_with_vulkan_or_gl() {
        assert_eq!(
            variables(false, true, Preference::NotSaid, NONE),
            [("WGPU_BACKEND", "dx12"), ("WGPU_POWER_PREF", "low")]
        );
        assert_eq!(
            variables(false, false, Preference::NotSaid, NONE),
            [("WGPU_BACKEND", "vulkan,gl"), ("WGPU_POWER_PREF", "low")]
        );
    }

    #[test]
    fn the_card_that_saves_power_unless_the_system_says_otherwise() {
        for (preference, power) in [
            (Preference::NotSaid, "low"),
            (Preference::PowerSaving, "low"),
            (Preference::HighPerformance, "high"),
        ] {
            let set = variables(false, true, preference, NONE);
            assert!(set.contains(&("WGPU_POWER_PREF", power)), "{preference:?}");
        }
    }

    #[test]
    fn what_a_person_has_set_is_left_alone() {
        assert_eq!(
            variables(false, true, Preference::NotSaid, |name| name ==
                "WGPU_BACKEND"),
            [("WGPU_POWER_PREF", "low")]
        );
        assert_eq!(variables(false, true, Preference::NotSaid, |_| true), []);
    }

    #[cfg(feature = "window")]
    #[test]
    fn only_an_adapter_on_the_processor_is_a_stand_in() {
        use iced_wgpu::wgpu::DeviceType;

        for (kind, stand_in) in [
            (DeviceType::Cpu, true),
            (DeviceType::DiscreteGpu, false),
            (DeviceType::IntegratedGpu, false),
            (DeviceType::VirtualGpu, false),
            (DeviceType::Other, false),
        ] {
            assert_eq!(
                Adapter::of("name".to_string(), kind).stand_in,
                stand_in,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn pages_are_drawn_on_the_processor_where_the_card_cannot_start() {
        let processor = || Ok::<_, &str>("processor");
        assert_eq!(
            card_or_processor(|| Ok("card"), processor),
            Ok(("card", true))
        );
        assert_eq!(
            card_or_processor(|| Err("no adapter"), processor),
            Ok(("processor", false))
        );
        assert_eq!(
            card_or_processor(|| panic!("the driver"), processor),
            Ok(("processor", false))
        );
        assert_eq!(
            card_or_processor(|| Err::<&str, _>("no adapter"), || Err("nor this")),
            Err("nor this")
        );
    }

    #[test]
    fn what_is_said_of_the_two_adapters() {
        let (one, two) = (Some((1, 0)), Some((2, 0)));
        assert_eq!(adapters_note(one, one, false), "the same as the window's");
        assert!(adapters_note(one, two, false).starts_with("not the one"));
        for (window, pages) in [(None, one), (one, None), (None, None)] {
            assert_eq!(
                adapters_note(window, pages, false),
                "not known to be the window's"
            );
        }
        assert_eq!(
            adapters_note(None, one, true),
            "the window is drawn by the processor"
        );
    }

    #[test]
    fn the_windows_setting_is_read() {
        for (text, preference) in [
            ("GpuPreference=2;", Preference::HighPerformance),
            ("GpuPreference=1;", Preference::PowerSaving),
            ("GpuPreference=0;", Preference::NotSaid),
            (
                "SwapEffectUpgradeEnable=1;GpuPreference=2;",
                Preference::HighPerformance,
            ),
            ("", Preference::NotSaid),
        ] {
            assert_eq!(preference_of(text), preference, "{text}");
        }
    }

    #[test]
    fn the_software_renderer_is_asked_for_after_the_decision_unless_it_is_the_card() {
        let order = |card| {
            let steps = std::cell::RefCell::new(Vec::new());
            let way = pages_on_the_card(
                || {
                    steps.borrow_mut().push("decide");
                    Way {
                        card,
                        by_the_list: false,
                        why: String::new(),
                    }
                },
                || steps.borrow_mut().push("ask for software"),
            );
            (way.card, steps.into_inner())
        };
        assert_eq!(order(false), (false, vec!["decide", "ask for software"]));
        assert_eq!(order(true), (true, vec!["decide"]));
    }

    #[test]
    fn the_answer_of_the_process_that_tries_the_card_is_read() {
        let answer = probe_answer("Intel", "Mesa Intel(R) UHD", "4.6 Mesa 24.0.9");
        let output = format!("a line of the driver's own\n{answer}\n");
        assert_eq!(
            driver_of_answer(&output),
            Some(Driver::of_gl(
                "Intel",
                "Mesa Intel(R) UHD",
                "4.6 Mesa 24.0.9"
            ))
        );
        assert_eq!(driver_of_answer("nothing"), None);
    }
}
