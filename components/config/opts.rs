/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Options are global configuration options that are initialized once and cannot be changed at
//! runtime.

use core::str::FromStr;
use std::default::Default;
use std::path::PathBuf;
use std::sync::OnceLock;

use num_enum::TryFromPrimitive;
use serde::{Deserialize, Serialize};
use strum::{
    AsRefStr, Display as EnumDisplay, EnumCount, EnumIter, EnumMessage, EnumString,
    IntoEnumIterator,
};

/// The set of global options supported by Servo. The values for these can be configured during
/// initialization of Servo and cannot be changed later at runtime.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Opts {
    /// `None` to disable the time profiler or `Some` to enable it with either:
    ///
    ///  - an interval in seconds to cause it to produce output on that interval.
    ///  - a file path to write profiling info to a TSV file upon Servo's termination.
    pub time_profiling: Option<OutputOptions>,

    /// When the profiler is enabled, this is an optional path to dump a self-contained HTML file
    /// visualizing the traces as a timeline.
    pub time_profiler_trace_path: Option<String>,

    /// True to exit on thread failure instead of displaying about:failure.
    pub hard_fail: bool,

    /// Debug options that are used by developers to control Servo
    /// behavior for debugging purposes.
    pub debug: DiagnosticsLogging,

    /// Whether we're running in multiprocess mode.
    pub multiprocess: bool,

    /// Whether to force using ipc_channel instead of crossbeam_channel in singleprocess mode. Does
    /// nothing in multiprocess mode.
    pub force_ipc: bool,

    /// Whether we want background hang monitor enabled or not
    pub background_hang_monitor: bool,

    /// Whether to ask for a lockdown of child processes (`--sandbox`, with `multiprocess`). On
    /// Linux it is the test lockdown of `docs/design/process-lockdown-linux.md`, and on Windows
    /// the pieces of `docs/design/process-lockdown-windows.md` that are turned on. A child that
    /// is asked to be locked down is not started on a system that has no lockdown yet: see
    /// `docs/design/process-launch.md`.
    pub sandbox: bool,

    /// True to write no line of the engine's log, in this process and in its content processes.
    /// The messages still reach the constellation, which makes crash reports from them. The
    /// browser window sets it unless `RUST_LOG` is set: the log is for developers, not for the
    /// output of a browser that people use (issue #2023).
    pub quiet_log: bool,

    /// How many threads a content process is to use for what runs side by side, as the first
    /// process counts them ([`std::thread::available_parallelism`]). `None` in the first process,
    /// which counts for itself. A locked-down content process cannot read the limit of its control
    /// group (issue #938).
    pub parallelism: Option<usize>,

    /// The program that serves as a content process, which the embedder names. It is started with
    /// `--content-process` and the name of a connection, and must pass both to
    /// `servo::run_content_process` before it does anything else. `None` is the program that is
    /// running now. servoshell names itself.
    pub content_process_program: Option<PathBuf>,

    /// Probability of randomly closing a pipeline,
    /// used for testing the hardening of the constellation.
    pub random_pipeline_closure_probability: Option<f32>,

    /// The seed for the RNG used to randomly close pipelines,
    /// used for testing the hardening of the constellation.
    pub random_pipeline_closure_seed: Option<usize>,

    /// Load shaders from disk.
    pub shaders_path: Option<PathBuf>,

    /// Directory for storing data such as local storage and cookies. If this is `None`, then a
    /// temporary directory will be used.
    pub storage_directory: Option<PathBuf>,

    /// Directory for storing cached data such as HTTP disk cache. If this is `None`, then a
    /// temporary directory will be used.
    pub cache_directory: Option<PathBuf>,

    /// Path to PEM encoded SSL CA certificate store.
    pub certificate_path: Option<String>,

    /// Path to a hosts file (like `/etc/hosts`).
    /// Ignored if the `HOST_FILE` environment variable is set.
    pub host_file: Option<PathBuf>,

    /// Whether or not to completely ignore SSL certificate validation errors.
    /// TODO: We should see if we can eliminate the need for this by fixing
    /// <https://github.com/servo/servo/issues/30080>.
    pub ignore_certificate_errors: bool,

    /// Unminify all JavaScript and write the contents to disk.
    pub unminify_js: bool,

    /// Unminify all CSS and write the contents to disk.
    pub unminify_css: bool,

    /// A directory to write unminified sources to. If `None`, they will be written to a temporary
    /// directory.
    pub unminification_output_directory: Option<PathBuf>,

    /// A directory with local script source overrides. This allows the embedder to override the
    /// contents of scripts with one from the local disk.
    pub local_script_source_override: Option<String>,

    /// The system's time zone, as an IANA name such as `Europe/Stockholm`, which the first process
    /// finds out at its start. A content process is told it here: it is not to read a file or a
    /// registry key for it. `document.lastModified` uses it, and `Intl` and `Date` on Boa; with
    /// `None` they are in UTC.
    pub time_zone: Option<String>,

    /// The system's language, such as `sv-SE`, which the first process finds out at its start
    /// (issue #1976). `navigator.language` and `Accept-Language` give it unless the preference
    /// `intl_locale_override` is set; with `None` they give `en-US`.
    pub system_locale: Option<String>,
}

/// The set of diagnostic options that can be enabled in Servo.
#[repr(i32)]
#[derive(
    AsRefStr,
    Copy,
    Clone,
    Debug,
    EnumCount,
    EnumDisplay,
    EnumIter,
    EnumMessage,
    EnumString,
    PartialEq,
    TryFromPrimitive,
)]
pub enum DiagnosticsLoggingOption {
    /// Log the DOM after each restyle
    #[strum(to_string = "style-tree")]
    StyleTree,

    /// Log the rule tree
    #[strum(to_string = "rule-tree")]
    RuleTree,

    /// Log the fragment tree after each layout
    #[strum(to_string = "flow-tree")]
    FlowTree,

    /// Log the stacking context tree after each layout
    #[strum(to_string = "stacking-context-tree")]
    StackingContextTree,

    /// Log the scroll tree (the hierarchy of scrollable areas) after each layout
    #[strum(to_string = "scroll-tree")]
    ScrollTree,

    /// Log the display list after each layout
    #[strum(to_string = "display-list")]
    DisplayList,

    /// Log notifications when a relayout occurs
    #[strum(to_string = "relayout-event")]
    RelayoutEvent,

    /// Periodically log on which events script threads spend their processing time
    #[strum(to_string = "profile-script-events")]
    ProfileScriptEvents,

    /// Log the the hit/miss statistics for the style sharing cache after each restyle
    #[strum(to_string = "style-stats")]
    StyleStatistics,

    /// Log garbage collection passes and their durations
    #[strum(to_string = "gc-profile")]
    GcProfile,

    /// Log Progressive Web Metrics
    #[strum(to_string = "progressive-web-metrics")]
    ProgressiveWebMetrics,

    /// Log the accessibility tree
    #[strum(to_string = "accessibility-tree")]
    AccessibilityTree,
}

impl DiagnosticsLoggingOption {
    /// Returns a string representation of this variant that is compatible with
    /// [`FromStr::from_str`] and [`DiagnosticsLogging::extend_from_string`].
    /// This value can be used as a command-line argument for an application.
    pub fn help_option(&self) -> &str {
        self.as_ref()
    }

    /// Returns a string with a short description of the diagnostic option.
    /// This value can be used as a command-line argument description for an application.
    pub fn help_message(&self) -> &str {
        self.get_documentation()
            .expect("all variants of `DiagnosticsLoggingOption` should have a help message")
    }

    /// Returns an `Iterator` that can be used to iterate over all the diagnostic options
    /// supported by Servo. This is useful when constructing a help message that enumerates
    /// all possible diagnostic flags and their respective help messages.
    pub fn iter() -> impl Iterator<Item = Self> {
        <Self as IntoEnumIterator>::iter()
    }
}

/// The current configuration of the diagnostic options for Servo.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DiagnosticsLogging {
    options: [bool; DiagnosticsLoggingOption::COUNT],
}

impl DiagnosticsLogging {
    /// Create a new DiagnosticsLogging configuration.
    ///
    /// In builds with debug assertions enabled, this will automatically read and parse the
    /// SERVO_DIAGNOSTICS environment variable if it is set.
    pub fn new() -> Self {
        #[cfg(not(debug_assertions))]
        return DiagnosticsLogging::default();

        // Disabled for production and release builds
        #[cfg(debug_assertions)]
        {
            let mut config: DiagnosticsLogging = Default::default();
            if let Ok(diagnostics_var) = std::env::var("SERVO_DIAGNOSTICS") &&
                let Err(error) = config.extend_from_string(&diagnostics_var)
            {
                eprintln!("Could not parse debug logging option: {error}");
            };
            config
        }
    }

    /// Enables or disables the diagnostics represented by the given [`DiagnosticsLoggingOption`]
    /// variant.
    pub fn toggle_option(&mut self, option: DiagnosticsLoggingOption, enabled: bool) {
        self.options[option as usize] = enabled;
    }

    /// Returns true if the given diagnostic option is enabled.
    pub fn is_enabled(&self, option: DiagnosticsLoggingOption) -> bool {
        self.options[option as usize]
    }

    /// Extend the current configuration with additional options.
    ///
    /// Parses the string and merges any enabled options into the current configuration.
    pub fn extend_from_string(&mut self, option_string: &str) -> Result<(), String> {
        for option in option_string.split(',') {
            let option = option.trim();
            match DiagnosticsLoggingOption::from_str(option) {
                Ok(flag) => self.toggle_option(flag, true),
                Err(_) => return Err(format!("Unknown diagnostic option: {option}")),
            };
        }

        Ok(())
    }
}

/// The destination for the time profiler reports.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum OutputOptions {
    FileName(String),
    Stdout(f64),
}

impl Opts {
    /// The options that a content process is given (issue #94, gap G13 of
    /// `docs/design/process-split.md`; the list is in `docs/design/process-other-files.md`).
    ///
    /// The copy also says how many threads to use ([`Opts::parallelism`]). Of the options,
    /// only these are copied: `hard_fail`, `debug`, `multiprocess`, `force_ipc`,
    /// `background_hang_monitor`, `sandbox` and `quiet_log`, which a content process reads, and
    /// the four options
    /// of the debugging aids (`unminify_js`, `unminify_css`, `unminification_output_directory` and
    /// `local_script_source_override`), which read and write files and start a program, and so are
    /// **switched off in a content process that is locked down** (see
    /// [`Opts::off_in_locked_down_content_processes`]). The paths that only the first process
    /// uses (the directories of storage and cache, the certificate file, the hosts file, the
    /// shaders, the program that serves as content process), the profilers' output, the
    /// certificate switch and the options of the constellation's tests are not copied: the copy has
    /// their defaults.
    ///
    /// Every field is named here, so that a field added to `Opts` does not compile until somebody
    /// has said whether a content process gets it.
    pub fn for_content_process(&self) -> Opts {
        let Opts {
            time_profiling: _,
            time_profiler_trace_path: _,
            hard_fail,
            debug,
            multiprocess,
            force_ipc,
            background_hang_monitor,
            sandbox,
            quiet_log,
            content_process_program: _,
            random_pipeline_closure_probability: _,
            random_pipeline_closure_seed: _,
            shaders_path: _,
            storage_directory: _,
            cache_directory: _,
            certificate_path: _,
            host_file: _,
            ignore_certificate_errors: _,
            unminify_js,
            unminify_css,
            unminification_output_directory,
            local_script_source_override,
            parallelism: _,
            time_zone,
            system_locale,
        } = self;
        let debugging_aids = !*sandbox;
        Opts {
            hard_fail: *hard_fail,
            debug: debug.clone(),
            multiprocess: *multiprocess,
            force_ipc: *force_ipc,
            background_hang_monitor: *background_hang_monitor,
            sandbox: *sandbox,
            quiet_log: *quiet_log,
            parallelism: self.parallelism(),
            unminify_js: *unminify_js && debugging_aids,
            unminify_css: *unminify_css && debugging_aids,
            unminification_output_directory: unminification_output_directory
                .clone()
                .filter(|_| debugging_aids),
            local_script_source_override: local_script_source_override
                .clone()
                .filter(|_| debugging_aids),
            time_zone: time_zone.clone(),
            system_locale: system_locale.clone(),
            ..Opts::default()
        }
    }

    /// How many threads to use for what runs side by side: what the first process said
    /// ([`Opts::parallelism`](field@Opts::parallelism)), or else what this process counts.
    pub fn parallelism(&self) -> Option<usize> {
        self.parallelism.or_else(|| {
            std::thread::available_parallelism()
                .ok()
                .map(std::num::NonZeroUsize::get)
        })
    }

    /// The debugging aids that are set and that a content process under `--sandbox` will not
    /// honour, by the name of their option: they write files, read a script from the disk and
    /// start `js-beautify`, which a locked-down content process may not do. Empty if `--sandbox`
    /// is not on. The first process says so once, in its log.
    pub fn off_in_locked_down_content_processes(&self) -> Vec<&'static str> {
        if !self.sandbox {
            return Vec::new();
        }
        let mut off = Vec::new();
        if self.unminify_js {
            off.push("unminify_js");
        }
        if self.unminify_css {
            off.push("unminify_css");
        }
        if self.unminification_output_directory.is_some() {
            off.push("unminification_output_directory");
        }
        if self.local_script_source_override.is_some() {
            off.push("local_script_source_override");
        }
        off
    }
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            time_profiling: None,
            time_profiler_trace_path: None,
            hard_fail: true,
            multiprocess: false,
            force_ipc: false,
            background_hang_monitor: false,
            random_pipeline_closure_probability: None,
            random_pipeline_closure_seed: None,
            sandbox: false,
            quiet_log: false,
            parallelism: None,
            content_process_program: None,
            debug: Default::default(),
            storage_directory: None,
            cache_directory: None,
            shaders_path: None,
            certificate_path: None,
            host_file: None,
            ignore_certificate_errors: false,
            unminify_js: false,
            unminify_css: false,
            unminification_output_directory: None,
            local_script_source_override: None,
            time_zone: None,
            system_locale: None,
        }
    }
}

// Make Opts available globally. This saves having to clone and pass
// opts everywhere it is used, which gets particularly cumbersome
// when passing through the DOM structures.
static OPTIONS: OnceLock<Opts> = OnceLock::new();

/// Initialize options.
///
/// Should only be called once at process startup.
/// Must be called before the first call to [`get`].
pub fn initialize_options(opts: Opts) {
    OPTIONS.set(opts).expect("Already initialized");
}

/// Get the servo options
///
/// If the servo options have not been initialized by calling [`initialize_options`], then the
/// options will be initialized to default values. Outside of tests the options should be
/// explicitly initialized.
#[inline]
pub fn get() -> &'static Opts {
    // In unit-tests using default options reduces boilerplate.
    // We can't use `cfg(test)` since that only is enabled when this crate
    // is compiled in test mode.
    // We rely on the `expect` in `initialize_options` to inform us if refactoring
    // causes a `get` call to move before `initialize_options`.
    OPTIONS.get_or_init(Default::default)
}

#[test]
fn test_parsing_of_diagnostics_logging_options() {
    assert!(DiagnosticsLoggingOption::iter().collect::<Vec<_>>().len() > 0);

    let mut diagnostics = DiagnosticsLogging::new();
    for option in DiagnosticsLoggingOption::iter() {
        assert_eq!(diagnostics.is_enabled(option), false);
    }

    assert!(
        diagnostics
            .extend_from_string("profile-script-events,style-stats")
            .is_ok()
    );
    assert!(diagnostics.is_enabled(DiagnosticsLoggingOption::ProfileScriptEvents));
    assert!(diagnostics.is_enabled(DiagnosticsLoggingOption::StyleStatistics));
    assert!(!diagnostics.is_enabled(DiagnosticsLoggingOption::ProgressiveWebMetrics));

    assert!(
        diagnostics
            .extend_from_string("profile-script-events,syle-stats")
            .is_err()
    );

    let mut diagnostics = DiagnosticsLogging::new();
    for option in DiagnosticsLoggingOption::iter() {
        assert_eq!(
            DiagnosticsLoggingOption::from_str(option.help_option()),
            Ok(option)
        );

        assert!(!diagnostics.is_enabled(option));
        assert!(diagnostics.extend_from_string(option.help_option()).is_ok());
        assert!(diagnostics.is_enabled(option),);
    }
}

#[test]
fn a_content_process_is_given_only_the_options_on_the_list() {
    let mut opts = Opts {
        time_profiling: Some(OutputOptions::FileName("/secret/profile.tsv".into())),
        time_profiler_trace_path: Some("/secret/trace.html".into()),
        hard_fail: false,
        multiprocess: true,
        force_ipc: true,
        background_hang_monitor: true,
        sandbox: false,
        quiet_log: true,
        parallelism: None,
        content_process_program: Some("/secret/servoshell".into()),
        random_pipeline_closure_probability: Some(0.5),
        random_pipeline_closure_seed: Some(7),
        shaders_path: Some("/secret/shaders".into()),
        storage_directory: Some("/secret/storage".into()),
        cache_directory: Some("/secret/cache".into()),
        certificate_path: Some("/secret/ca.pem".into()),
        host_file: Some("/secret/hosts".into()),
        ignore_certificate_errors: true,
        unminify_js: true,
        unminify_css: true,
        unminification_output_directory: Some("/unminified".into()),
        local_script_source_override: Some("/scripts".into()),
        time_zone: Some("Europe/Stockholm".into()),
        system_locale: Some("sv-SE".into()),
        ..Opts::default()
    };
    opts.debug
        .toggle_option(DiagnosticsLoggingOption::GcProfile, true);

    let given = opts.for_content_process();
    // What a content process reads is kept.
    assert!(!given.hard_fail);
    assert!(given.multiprocess && given.force_ipc && given.background_hang_monitor);
    assert!(given.debug.is_enabled(DiagnosticsLoggingOption::GcProfile));
    assert!(!given.sandbox);
    assert!(given.quiet_log);
    // The first process counts the threads for the content process (issue #938).
    assert_eq!(
        given.parallelism,
        std::thread::available_parallelism()
            .ok()
            .map(std::num::NonZeroUsize::get)
    );
    // What a process was told, it passes on, and it counts nothing itself.
    let told = Opts {
        parallelism: Some(12345),
        ..Opts::default()
    };
    assert_eq!(told.parallelism(), Some(12345));
    assert_eq!(told.for_content_process().parallelism, Some(12345));
    assert_eq!(told.for_content_process().time_zone, None);
    // The debugging aids work in a content process that is not locked down, as before.
    assert!(given.unminify_js && given.unminify_css);
    assert_eq!(
        given.unminification_output_directory,
        Some(PathBuf::from("/unminified"))
    );
    assert_eq!(
        given.local_script_source_override.as_deref(),
        Some("/scripts")
    );
    assert_eq!(given.time_zone.as_deref(), Some("Europe/Stockholm"));
    assert_eq!(given.system_locale.as_deref(), Some("sv-SE"));
    // What only the first process reads is not sent: no path, and no switch of the network.
    assert!(given.time_profiling.is_none() && given.time_profiler_trace_path.is_none());
    assert!(given.content_process_program.is_none());
    assert!(given.random_pipeline_closure_probability.is_none());
    assert!(given.random_pipeline_closure_seed.is_none());
    assert!(given.shaders_path.is_none());
    assert!(given.storage_directory.is_none() && given.cache_directory.is_none());
    assert!(given.certificate_path.is_none() && given.host_file.is_none());
    assert!(!given.ignore_certificate_errors);
    assert!(opts.off_in_locked_down_content_processes().is_empty());

    // With the test lockdown on, the debugging aids that write files, read scripts from the disk
    // and start a program are off, and the first process can say which.
    opts.sandbox = true;
    let locked_down = opts.for_content_process();
    assert!(locked_down.sandbox);
    assert!(!locked_down.unminify_js && !locked_down.unminify_css);
    assert!(locked_down.unminification_output_directory.is_none());
    assert!(locked_down.local_script_source_override.is_none());
    assert_eq!(
        opts.off_in_locked_down_content_processes(),
        [
            "unminify_js",
            "unminify_css",
            "unminification_output_directory",
            "local_script_source_override"
        ]
    );
    // Nothing is said about an aid that is not switched on.
    opts.unminify_js = false;
    opts.unminify_css = false;
    opts.unminification_output_directory = None;
    opts.local_script_source_override = None;
    assert!(opts.off_in_locked_down_content_processes().is_empty());
}

/// The options of a content process, as a content process of a default servoshell gets them, have
/// no path in them at all.
#[test]
fn the_options_of_a_content_process_hold_no_path() {
    let opts = Opts {
        storage_directory: Some("/home/person/storage".into()),
        cache_directory: Some("/home/person/cache".into()),
        certificate_path: Some("/home/person/ca.pem".into()),
        host_file: Some("/home/person/hosts".into()),
        shaders_path: Some("/home/person/shaders".into()),
        content_process_program: Some("/opt/browser/servoshell".into()),
        time_profiling: Some(OutputOptions::FileName("/home/person/p.tsv".into())),
        ..Opts::default()
    };
    let text = serde_json::to_string(&opts.for_content_process()).unwrap();
    assert!(
        !text.contains("/home/person") && !text.contains("/opt/browser"),
        "{text}"
    );
}
