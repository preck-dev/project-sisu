/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Preferences are the global configuration options that can be changed at runtime.

use std::env::consts::ARCH;
use std::sync::{RwLock, RwLockReadGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use servo_config_macro::ServoPreferences;

pub use crate::pref_util::PrefValue;

static PREFERENCES: RwLock<Preferences> = RwLock::new(Preferences::const_default());

/// A trait to be implemented by components that wish to be notified about runtime changes to the
/// global preferences for the current process.
pub trait PreferencesObserver: Send + Sync {
    /// This method is called when the global preferences have been updated. The argument to the
    /// method is an array of tuples where the first component is the name of the preference and
    /// the second component is the new value of the preference.
    fn prefs_changed(&self, _changes: &[(&'static str, PrefValue)]) {}
}

static OBSERVERS: RwLock<Vec<Box<dyn PreferencesObserver>>> = RwLock::new(Vec::new());

#[inline]
/// Get the current set of global preferences for Servo.
pub fn get() -> RwLockReadGuard<'static, Preferences> {
    PREFERENCES.read().unwrap()
}

/// Subscribe to notifications about changes to the global preferences for the current process.
pub fn add_observer(observer: Box<dyn PreferencesObserver>) {
    OBSERVERS.write().unwrap().push(observer);
}

/// Update the values of the global preferences for the current process. This also notifies the
/// observers previously added using [`add_observer`].
pub fn set(preferences: Preferences) {
    // Get list of changes, returning early if the preferences haven't changed.
    let changed = preferences.diff(&PREFERENCES.read().unwrap());
    if changed.is_empty() {
        return;
    }

    // Map between Stylo preference names and Servo preference names.
    stylo_static_prefs::set_pref!("layout.threads", preferences.layout_threads as i32);
    stylo_static_prefs::set_pref!(
        "layout.css.anchor-positioning.enabled",
        preferences.layout_css_anchor_positioning_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.backdrop-filter.enabled",
        preferences.layout_css_backdrop_filter_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.columns.enabled",
        preferences.layout_css_columns_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.container-queries.enabled",
        preferences.layout_css_container_queries_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.ellipse-corners.enabled",
        preferences.layout_css_ellipse_corners_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.font-variations.enabled",
        preferences.layout_css_font_variations_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.masking.enabled",
        preferences.layout_css_masking_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.word-break.break-word.enabled",
        preferences.layout_css_word_break_break_word_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.scroll-behavior.enabled",
        preferences.layout_css_scroll_behavior_enabled
    );
    // The `display: math` CSS value is part of the same experimental MathML feature
    // as the `MathMLElement` interface, so a single pref enables both.
    stylo_static_prefs::set_pref!(
        "layout.css.display-math.enabled",
        preferences.mathml_core_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.math-properties.enabled",
        preferences.mathml_core_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.has-selector.enabled",
        preferences.layout_css_has_selector_enabled
    );
    // The two are switched on together: a page that fills its words with a background sets
    // their fill colour to `transparent`, and without the clip they would vanish.
    stylo_static_prefs::set_pref!(
        "layout.css.webkit-text-fill-color.enabled",
        preferences.layout_css_webkit_text_fill_color_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.background-clip.text.enabled",
        preferences.layout_css_webkit_text_fill_color_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.text-overflow.enabled",
        preferences.layout_css_text_overflow_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.text-combine-upright.enabled",
        preferences.layout_css_writing_mode_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.writing-mode.enabled",
        preferences.layout_css_writing_mode_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.writing-mode.sideways.enabled",
        preferences.layout_css_writing_mode_enabled
    );
    stylo_static_prefs::set_pref!(
        "layout.css.writing-mode.text-orientation.enabled",
        preferences.layout_css_writing_mode_enabled
    );
    stylo_static_prefs::set_pref!("layout.css.baseline-metric.modern.enabled", true);
    // `counter-reset`, `counter-increment` and `counter-set`, which numbered lists need.
    stylo_static_prefs::set_pref!("layout.css.counters.enabled", true);
    stylo_static_prefs::set_pref!("layout.css.display-grid-lanes.enabled", true);

    *PREFERENCES.write().unwrap() = preferences;

    for observer in &*OBSERVERS.read().unwrap() {
        observer.prefs_changed(&changed);
    }
}

/// A convenience macro for accessing a preference value using its static path.
/// Passing an invalid path is a compile-time error.
///
/// The lock is let go before the value is given back. Without the `let`, the guard would live
/// until the end of the caller's whole statement, and a second `pref!` there would wait behind
/// a writer that waits for the first one: a deadlock.
#[macro_export]
macro_rules! pref {
    ($name: ident) => {{
        let value = $crate::prefs::get().$name.clone();
        value
    }};
}

/// The groups of preferences that a content process is given, by the start of their names
/// (`Preferences::for_content_process`): the DOM, the JavaScript engine, layout and style, fonts,
/// media, and the smaller groups that script and layout read. The list is written out in
/// `docs/design/process-other-files.md`; a test holds both to the same names.
pub const CONTENT_PROCESS_PREFIXES: &[&str] = &[
    "accessibility_",
    "container_",
    "css_",
    "dom_",
    "editing_",
    "expensive_accessibility_",
    "expose_",
    "fonts_",
    "inspector_",
    "intl_",
    "js_",
    "largest_",
    "layout_",
    "mathml_",
    "media_",
    "perf_",
    "viewport_",
    "webgl_",
];

/// The preferences that a content process is given and that are not in a group of
/// [`CONTENT_PROCESS_PREFIXES`]: the one of the developer tools that script reads, the delay
/// after which a hidden page gives back its pictures, the colour behind the page, the thread
/// pools of the content process itself, and the user agent that `navigator` reports. Not given,
/// so that only the first process has them: the whole `network_` group, the proxies among them,
/// `gfx_`, the address of the developer tools' server, the size of the session history, the log
/// filter and the embedder's name.
pub const CONTENT_PROCESS_NAMES: &[&str] = &[
    "devtools_server_enabled",
    // Read by the script thread when its page is hidden. The rest of `image_` is not given.
    "image_hidden_release_delay_ms",
    // `document.cookie`, `cookieStore` and the storage of an embedded document. The list of
    // excepted sites is not given: a page is told the answer for itself
    // (`net_traits::third_party::excepts`).
    "network_cookies_third_party_blocked",
    "shell_background_color_rgba",
    // Script makes the storage keys: without this a page would keep its storage when it is off.
    "storage_enabled",
    "thread_pool_canvas_workers",
    "thread_pool_fallback_workers",
    "thread_pool_workers_max",
    "user_agent",
];

/// The set of global preferences supported by Servo.
///
/// Each preference has a default value that determines its initial state. These defaults
/// fall into roughly three categories:
/// - **Stable**: enabled by default.
/// - **Experimental**: disabled by default, but intended to be enabled for experimental use.
/// - **Unstable**: disabled by default.
///
/// For a full overview of which preferences are experimental, see the
/// [experimental features documentation](https://book.servo.org/design-documentation/experimental-features.html).
#[derive(Clone, Deserialize, Serialize, ServoPreferences)]
pub struct Preferences {
    pub fonts_default: String,
    pub fonts_serif: String,
    pub fonts_sans_serif: String,
    pub fonts_monospace: String,
    pub fonts_default_size: u64,
    pub fonts_default_monospace_size: u64,
    /// The amount of time that a half cycle of a text caret blink takes in milliseconds.
    /// If this value is less than or equal to zero, then caret blink is disabled.
    pub editing_caret_blink_time: u64,
    pub css_animations_testing_enabled: bool,
    /// Start the devtools server at startup
    pub devtools_server_enabled: bool,
    /// The address:port the devtools server listens to, default to 127.0.0.1:7000.
    pub devtools_server_listen_address: String,
    /// Maximum number of bytes of each network response body that is sent to devtools.
    pub devtools_network_response_body_limit: i64,
    // feature: WebGPU | #24706 | Web/API/WebGPU_API
    pub dom_webgpu_enabled: bool,
    /// List of comma-separated backends to be used by wgpu.
    pub dom_webgpu_wgpu_backend: String,
    // feature: Adopted Stylesheet | #38132 | Web/API/Document/adoptedStyleSheets
    pub dom_adoptedstylesheet_enabled: bool,
    pub dom_allow_preloading_module_descendants: bool,
    // feature: Clipboard API | #36084 | Web/API/Clipboard_API
    pub dom_async_clipboard_enabled: bool,
    pub dom_bluetooth_enabled: bool,
    pub dom_bluetooth_testing_enabled: bool,
    pub dom_allow_scripts_to_close_windows: bool,
    // feature: Media Capture and Streams API | #26861 | Web/API/Media_Capture_and_Streams_API
    pub dom_canvas_capture_enabled: bool,
    pub dom_canvas_text_enabled: bool,
    /// Selects the canvas backend.
    ///
    /// The only implemented backend is `vello_cpu`; empty and unknown values
    /// also select it, to make it easier to add backends in future.
    pub dom_canvas_backend: String,
    /// Maximum number of buffered canvas commands before an automatic flush is triggered.
    ///
    /// A lower value keeps the paint thread fed with work (better parallelism),
    /// while a higher value improves batching efficiency (fewer channel operations, lower power).
    ///
    /// See <https://github.com/servo/servo/pull/45301> for measurements.
    pub dom_canvas_msg_buffer_size: u64,
    pub dom_composition_event_enabled: bool,
    // feature: Credential Management API | #38788 | Web/API/Credential_Management_API
    pub dom_credential_management_enabled: bool,
    // feature: WebCrypto API | #40687 | Web/API/Web_Crypto_API
    pub dom_crypto_subtle_enabled: bool,
    pub dom_document_dblclick_timeout: u64,
    pub dom_document_dblclick_dist: u64,
    // feature: File and Directory Entries API | #45653 | Web/API/File_and_Directory_Entries_API
    pub dom_entries_api_enabled: bool,
    // feature: Document.execCommand | #25005 | Web/API/Document/execCommand
    pub dom_exec_command_enabled: bool,
    // feature: CSS Font Loading API | #29376 | Web/API/CSS_Font_Loading_API
    pub dom_fontface_enabled: bool,
    pub dom_fullscreen_test: bool,
    // feature: Gamepad API | #10977 | Web/API/Gamepad_API
    pub dom_gamepad_enabled: bool,
    // feature: Geolocation API | #38903 | Web/API/Geolocation_API
    pub dom_geolocation_enabled: bool,
    /// Make the built-in geolocation backend report a fixed position instead of reporting that
    /// no position is available for testing purposes.
    pub dom_geolocation_test_position_enabled: bool,
    /// The accuracy, in meters, reported when `dom_geolocation_test_position_enabled` is set.
    pub dom_geolocation_test_accuracy: f64,
    /// The heading, in degrees, reported when `dom_geolocation_test_position_enabled` is set.
    pub dom_geolocation_test_heading: f64,
    /// The latitude, in degrees, reported when `dom_geolocation_test_position_enabled` is set.
    pub dom_geolocation_test_latitude: f64,
    /// The longitude, in degrees, reported when `dom_geolocation_test_position_enabled` is set.
    pub dom_geolocation_test_longitude: f64,
    /// The speed, in meters per second, reported when `dom_geolocation_test_position_enabled`
    /// is set.
    pub dom_geolocation_test_speed: f64,
    // feature: Screen Wake Lock API | #43615 | Web/API/Screen_Wake_Lock_API
    pub dom_wakelock_enabled: bool,
    /// Media Source Extensions (issue #2699). Off until sound and pictures work together.
    pub dom_mediasource_enabled: bool,
    // feature: IndexedDB | #6963 | Web/API/IndexedDB_API
    pub dom_indexeddb_enabled: bool,
    /// For tests: the bytes that one site may keep in IndexedDB. 0 for the limit of the browser.
    pub dom_indexeddb_site_limit_bytes: i64,
    /// The same for all sites together. For tests.
    pub dom_indexeddb_total_limit_bytes: i64,
    // feature: IntersectionObserver | #35767 | Web/API/Intersection_Observer_API
    pub dom_intersection_observer_enabled: bool,
    pub dom_microdata_testing_enabled: bool,
    // feature: Navigator.registerProtocolHandler() | #40615 | Web/API/Navigator/registerProtocolHandler
    pub dom_navigator_protocol_handlers_enabled: bool,
    // feature: Notification API | #34841 | Web/API/Notifications_API
    pub dom_notification_enabled: bool,
    // feature: OffscreenCanvas | #34111 | Web/API/OffscreenCanvas
    pub dom_offscreen_canvas_enabled: bool,
    pub dom_parallel_css_parsing_enabled: bool,
    // feature: Permissions API | #31235 | Web/API/Permissions_API
    pub dom_permissions_enabled: bool,
    pub dom_permissions_testing_allowed_in_nonsecure_contexts: bool,
    // feature: Sanitizer API | #43948 | Web/API/HTML_Sanitizer_API
    pub dom_sanitizer_enabled: bool,
    pub dom_script_asynch: bool,
    // feature: Storage API | #43976 | Web/API/Storage_API
    pub dom_storage_manager_api_enabled: bool,
    // feature: ServiceWorker | #36538 | Web/API/Service_Worker_API
    pub dom_serviceworker_enabled: bool,
    pub dom_serviceworker_timeout_seconds: u64,
    // feature: SharedWorker | #7458 | Web/API/SharedWorker
    pub dom_sharedworker_enabled: bool,
    pub dom_servo_helpers_enabled: bool,
    pub dom_servoparser_async_html_tokenizer_enabled: bool,
    // feature: Web Speech API | #38270 | Web/API/Web_Speech_API
    pub dom_speech_synthesis_enabled: bool,
    pub dom_testbinding_enabled: bool,
    pub dom_testbinding_prefcontrolled_enabled: bool,
    pub dom_testbinding_prefcontrolled2_enabled: bool,
    pub dom_testbinding_preference_value_falsy: bool,
    pub dom_testbinding_preference_value_quote_string_test: String,
    pub dom_testbinding_preference_value_space_string_test: String,
    pub dom_testbinding_preference_value_string_empty: String,
    pub dom_testbinding_preference_value_string_test: String,
    pub dom_testbinding_preference_value_truthy: bool,
    pub dom_testing_element_activation_enabled: bool,
    pub dom_testing_html_input_element_select_files_enabled: bool,
    /// For tests, while no player takes the frames (issue #2699): `MediaSource` takes every
    /// type that the segment readers read.
    pub dom_testing_mediasource_types_enabled: bool,
    pub dom_testperf_enabled: bool,
    // https://testutils.spec.whatwg.org#availability
    pub dom_testutils_enabled: bool,
    /// <https://w3c.github.io/touch-events/#conditionally-exposing-legacy-touch-event-apis>
    pub dom_touch_events_legacy_apis_enabled: bool,
    /// Set at the start if the computer has a touch screen (`docs/design/idle-and-touch.md`).
    pub dom_touch_screen_present: bool,
    /// <https://html.spec.whatwg.org/multipage/#transient-activation-duration>
    pub dom_transient_activation_duration_ms: i64,
    // feature: Web Animations | #36950 | Web/API/Web_Animations_API
    pub dom_web_animations_enabled: bool,
    /// `WebAssembly` on a build that runs script on Boa. A module is compiled in a process of its
    /// own, held to limits; with the process split off that gives no isolation (issue 1990).
    /// SpiderMonkey's `WebAssembly` is `js_wasm_enabled`.
    pub dom_webassembly_boa_enabled: bool,
    /// Enable WebGL2 APIs.
    // feature: WebGL2 | #41394 | Web/API/WebGL2RenderingContext
    pub dom_webgl2_enabled: bool,
    // feature: WebRTC | #41396 | Web/API/WebRTC_API
    pub dom_webrtc_enabled: bool,
    // feature: WebRTC Transceiver | #41396 | Web/API/RTCRtpTransceiver
    pub dom_webrtc_transceiver_enabled: bool,
    pub dom_webxr_enabled: bool,
    pub dom_webxr_test: bool,
    pub dom_webxr_first_person_observer_view: bool,
    pub dom_webxr_glwindow_enabled: bool,
    pub dom_webxr_glwindow_left_right: bool,
    pub dom_webxr_glwindow_red_cyan: bool,
    pub dom_webxr_glwindow_spherical: bool,
    pub dom_webxr_glwindow_cubemap: bool,
    pub dom_webxr_hands_enabled: bool,
    // feature: WebXR Layers | #27468 | Web/API/XRCompositionLayer
    pub dom_webxr_layers_enabled: bool,
    pub dom_webxr_openxr_enabled: bool,
    pub dom_webxr_sessionavailable: bool,
    pub dom_webxr_unsafe_assume_user_intent: bool,
    pub dom_worklet_enabled: bool,
    pub dom_worklet_blockingsleep_enabled: bool,
    pub dom_worklet_testing_enabled: bool,
    pub dom_worklet_timeout_ms: u64,
    /// <https://drafts.csswg.org/cssom-view/#the-visualviewport-interface>
    // feature: VisualViewport | #41341 | Web/API/VisualViewport
    pub dom_visual_viewport_enabled: bool,
    /// The name of the embedder product.
    pub embedder_name: String,
    /// True to compile all WebRender shaders when Servo initializes. This is mostly
    /// useful when modifying the shaders, to ensure they all compile after each change is
    /// made.
    pub gfx_precache_shaders: bool,
    /// Whether a page that can be scrolled has a scroll bar that lies over it. Off in the
    /// engine, as tests compare pictures; the browser's window has it on. The name begins
    /// with `gfx_` so that no content process gets it.
    pub gfx_scroll_bars_enabled: bool,
    /// Whether or not antialiasing is enabled for text rendering.
    pub gfx_text_antialiasing_enabled: bool,
    /// Whether or not subpixel antialiasing is enabled for text rendering.
    pub gfx_subpixel_text_antialiasing_enabled: bool,
    pub gfx_texture_swizzling_enabled: bool,
    /// How long, in milliseconds, a `WebView` is hidden before the decoded pixels of its pictures
    /// are given back. Less than 0: they stay. See `docs/design/hidden-pictures.md`.
    pub image_hidden_release_delay_ms: i64,
    /// The amount of image keys we request per batch for the image cache.
    pub image_key_batch_size: u64,
    /// Whether or not the DOM inspector should show shadow roots of user-agent shadow trees
    pub inspector_show_servo_internal_shadow_roots: bool,
    /// How long, in milliseconds, a wheel or a finger that a listener could prevent from
    /// scrolling waits for script's answer before it scrolls all the same
    /// (`docs/design/wheel-without-script.md`).
    pub input_event_script_wait_ms: i64,
    /// How long, in milliseconds, a step of a wheel that finds nothing to scroll waits at most
    /// for the layout of a page that has one outstanding.
    pub input_wheel_layout_wait_ms: i64,
    /// A locale tag (eg. es-ES) to use for language negotiation instead of the system locale.
    /// An empty string represents no override.
    /// TODO: Option<> support in PrefValue
    pub intl_locale_override: String,
    pub js_asmjs_enabled: bool,
    pub js_baseline_interpreter_enabled: bool,
    /// Whether to disable the jit within SpiderMonkey
    pub js_disable_jit: bool,
    pub js_baseline_jit_enabled: bool,
    pub js_baseline_jit_unsafe_eager_compilation_enabled: bool,
    pub js_ion_enabled: bool,
    pub js_ion_unsafe_eager_compilation_enabled: bool,
    /// How many MiB more the script thread of the page in front may keep of the scripts that it has
    /// read, beside what is bounded for each process (`docs/design/boa-swap/same-text.md`). 0: none.
    /// A computer with less than 8 GiB of memory gives half of it.
    pub js_kept_scripts_front_mib: u64,
    /// After how many seconds without use that thread gives the room back.
    pub js_kept_scripts_idle_seconds: u64,
    /// How often, in seconds, the browser looks whether memory is short while a thread has the room.
    pub js_kept_scripts_look_seconds: u64,
    /// Memory is short when less than this part of the system's memory is available, in percent.
    /// Nothing has the room then.
    pub js_kept_scripts_short_memory_percent: u64,
    pub js_mem_gc_compacting_enabled: bool,
    pub js_mem_gc_empty_chunk_count_min: u64,
    pub js_mem_gc_high_frequency_heap_growth_max: u64,
    pub js_mem_gc_high_frequency_heap_growth_min: u64,
    pub js_mem_gc_high_frequency_high_limit_mb: u64,
    pub js_mem_gc_high_frequency_low_limit_mb: u64,
    pub js_mem_gc_high_frequency_time_limit_ms: u64,
    /// How long, in milliseconds, a script thread shows nothing before its heap is collected;
    /// after that it is collected again at this interval if the heap has grown. 0 or less: never.
    pub js_mem_gc_hidden_delay_ms: i64,
    /// Whether or not incremental garbage collection is turned on. This is currently
    /// turned off by default as pre-barriers are not implemented yet. If turned on, it
    /// will likely lead to memory corruption.
    ///
    /// See <https://github.com/servo/servo/issues/7621>.
    pub js_mem_gc_incremental_enabled: bool,
    pub js_mem_gc_incremental_slice_ms: u64,
    pub js_mem_gc_low_frequency_heap_growth: u64,
    pub js_mem_gc_malloc_threshold_base_mb: u64,
    pub js_mem_gc_per_zone_enabled: bool,
    pub js_mem_gc_urgent_threshold_mb: u64,
    pub js_mem_gc_zeal_frequency: u64,
    pub js_mem_gc_zeal_level: u64,
    pub js_mem_max: i64,
    pub js_native_regex_enabled: bool,
    /// How many runtimes of a process are left, with their `JSContext` and all that is in it,
    /// when a thread ends by a panic, instead of destroyed (SpiderMonkey only). Later ones are
    /// destroyed. A dedicated worker that panics takes a place for itself and one for each
    /// runtime above it (its page's, and the workers' between) that is not left already.
    pub js_panicked_runtimes_left_max: u64,
    pub js_offthread_compilation_enabled: bool,
    pub js_timers_minimum_duration: u64,
    pub js_wasm_baseline_enabled: bool,
    pub js_wasm_enabled: bool,
    pub js_wasm_ion_enabled: bool,
    // feature: Container Timing| #48490 | Web/API/ContainerTiming
    pub container_timing_enabled: bool,
    // feature: Largest Contentful Paint | #42000 | Web/API/LargestContentfulPaint
    pub largest_contentful_paint_enabled: bool,
    pub layout_animations_test_enabled: bool,
    // feature: CSS Anchor Positioning | #50272 | Web/CSS/Guides/Anchor_positioning
    pub layout_css_anchor_positioning_enabled: bool,
    /// Enable support for `aspect-ratio` on non-replaced boxes.
    pub layout_css_aspect_ratio_enabled: bool,
    pub layout_css_backdrop_filter_enabled: bool,
    // feature: CSS Multicol | #22397 | Web/CSS/Guides/Multicol_layout
    pub layout_css_columns_enabled: bool,
    pub layout_css_container_queries_enabled: bool,
    pub layout_css_ellipse_corners_enabled: bool,
    // feature: Variable fonts | #38800 | Web/CSS/Guides/Fonts/Variable_fonts
    pub layout_css_font_variations_enabled: bool,
    // feature: CSS :has() selector | #25133 | Web/CSS/Reference/Selectors/:has
    pub layout_css_has_selector_enabled: bool,
    /// Enable the `mask-image` property and the properties that go with it.
    pub layout_css_masking_enabled: bool,
    /// Enable the `scroll-behavior` property.
    pub layout_css_scroll_behavior_enabled: bool,
    pub layout_css_text_overflow_enabled: bool,
    /// Enable the value `break-word` of the `word-break` property.
    pub layout_css_word_break_break_word_enabled: bool,
    pub layout_css_webkit_text_fill_color_enabled: bool,
    // feature: CSS writing modes | #2560 | Web/CSS/Guides/Writing_modes
    pub layout_css_writing_mode_enabled: bool,
    /// When the display list holds only what is near the visible area of the page
    /// (issue #2357). Empty, the default, or "burst": while lists follow each other quickly,
    /// with the whole page once it is at rest. "always": in every list, for tests. Anything
    /// else, such as "off": never.
    pub layout_display_list_interest_area: String,
    /// While the thumb of the page's scroll bar is held no list is cut (issue #2938), as long
    /// as the items of the page's last whole list took no more than this many bytes. A larger
    /// page is cut as at any other time. A page that has grown past it since its last whole list
    /// has the next one given up and is cut too (issue #2990). Below zero: always cut.
    pub layout_display_list_held_bar_max_bytes: i64,
    /// Whether pages are told that the person wants less motion: `prefers-reduced-motion` then
    /// answers `reduce`. A change reaches the pages that are open.
    pub layout_prefers_reduced_motion: bool,
    /// Whether steps of the wheel and of keys and smooth scrolls of scripts glide to their
    /// place. An embedder turns it off when the system asks for less motion, which pages are
    /// not told of by this.
    pub layout_scroll_glide_enabled: bool,
    pub layout_style_sharing_cache_enabled: bool,
    pub layout_threads: u64,
    /// The minimum number of parallelizable jobs required before turning on parallelism
    /// for a set of jobs.
    ///
    /// When deciding whether or not to parallelize layout, this is the minimum number of
    /// jobs that must be larger than [`Self::layout_parallelism_job_size_minimum`] to
    /// turn on parallelism. An exception is when doing box tree layout, where Servo does
    /// not know the depth of the tree. In that case any task that has more jobs than this
    /// value will be parallelized.
    ///
    /// The goal of these two values is to allow tuning Servo's parallelism for both wide
    /// and deep trees.
    pub layout_parallelism_job_count_minimum: u64,
    /// The minimum size of a layout job to be considered for parallelization.
    ///
    /// When deciding whether or not to parallelize layout, jobs greater than this size
    /// are counted when considering the [`Self::layout_parallelism_job_count_minimum`]
    /// threshold for turning on parallelism. Generally the size of the job is based on
    /// the number of tasks to process in the subtree. For instance, this might be the
    /// number of boxes to process in a box tree subtree.
    ///
    /// The goal of these two values is to allow tuning Servo's parallelism for both wide
    /// and deep trees.
    pub layout_parallelism_job_size_minimum: u64,
    /// feature: MathML | #49078 | Web/MathML
    pub mathml_core_enabled: bool,
    /// Enable hardware acceleration for video playback.
    pub media_glvideo_enabled: bool,
    /// The element that plays the sound of a media process, in the first process, as
    /// `gst-launch` takes it (issue #460). Empty: `autoaudiosink`.
    pub media_process_audio_sink: String,
    /// Play media in a locked-down process of its own for each content process (issue #460).
    /// Used only with multiprocess and `--sandbox`, on Linux. Not finished.
    pub media_process_enabled: bool,
    /// Enable a non-standard event handler for verifying behavior of media elements during tests.
    pub media_testing_enabled: bool,
    /// What the network keeps is kept apart by site (`docs/design/kept-apart.md`). Off, every
    /// request has the same partition. It is there to measure one build both ways, and is not in
    /// Settings.
    pub network_apart_enabled: bool,
    /// The default timeout set for establishing a network connection in seconds. This amount
    /// if for the entire process of connecting to an address. For instance, if a particular host is
    /// associated with multiple IP addresses, this timeout will be divided equally among
    /// each IP address.
    pub network_connection_timeout: u64,
    /// A site that is embedded in another one gets and sets no cookies, and keeps no storage
    /// (`docs/design/third-party.md`).
    pub network_cookies_third_party_blocked: bool,
    /// The sites in whose pages embedded sites have their cookies all the same. Each is the registered
    /// domain of a site in the address field, as a host name.
    pub network_cookies_third_party_allowed_sites: Vec<String>,
    /// How long, in seconds, the process that writes the body of a request may say nothing of
    /// it before the request ends as a network error. Each chunk starts the time again, so a
    /// body that comes slowly is not ended.
    pub network_request_body_timeout: u64,
    pub network_enforce_tls_enabled: bool,
    pub network_enforce_tls_localhost: bool,
    pub network_enforce_tls_onion: bool,
    /// Whether or not the HTTP cache is enabled.
    pub network_http_cache_enabled: bool,
    /// Whether or not the HTTP disk cache is enabled.
    pub network_http_disk_cache_enabled: bool,
    /// Maximum size of the disk cache file in bytes.
    pub network_http_disk_cache_size: u64,
    /// How long a request with `keepalive` may go on once its page is gone, in milliseconds.
    pub network_keepalive_time_after_page_ms: u64,
    /// Which proxy is used (`docs/design/proxy.md`, section 2): `none`, `manual`, `system` (the
    /// usual value) or `refuse`. A value that is not known refuses every request. Only the first
    /// process reads this and the two below (`components/net/door.rs`). Empty, the built-in value,
    /// is `system`.
    pub network_proxy_mode: String,
    /// The proxy of the mode `manual`: `[http://][user@]host[:port]`, never with a password.
    pub network_proxy_url: String,
    /// The destinations of the mode `manual` that do not use the proxy, separated by commas:
    /// host names, addresses and ranges of addresses.
    pub network_proxy_bypass: String,
    /// The weight of the http memory cache
    /// Notice that this is not equal to the number of different urls in the cache.
    pub network_http_cache_size: u64,
    pub network_local_directory_listing_enabled: bool,
    /// Force the use of `rust-webpki` verification for CA roots. If this is false (the
    /// default), then `rustls-platform-verifier` will be used, except on Android where
    /// `rust-webpki` is always used.
    pub network_use_webpki_roots: bool,
    /// The maximum content size we will forward for preallocation, defaults to 5MB
    pub network_max_content_length: u64,
    /// Experimental option. If enabled servo will attempt to optimize thread placement
    /// and/or priority of critical servo threads to optimize performance.
    #[doc(hidden)]
    pub perf_thread_boost_enabled: bool,
    /// The length of the session history, in navigations, for each `WebView. Back-forward
    /// cache entries that are more than `session_history_max_length` steps in the future or
    /// `session_history_max_length` steps in the past will be discarded. Navigating forward
    /// or backward to that entry will cause the entire page to be reloaded.
    pub session_history_max_length: i64,
    /// The number of entries that the session history of a `WebView` holds, the current one
    /// counted. Beyond it the oldest entry is forgotten, with the document that only it named
    /// (issue #2638). 50 is the bound of other browsers.
    pub session_history_max_entries: i64,
    /// The number of left pages that the histories of all `WebView`s together keep alive. Beyond
    /// it, the one that was left longest ago is discarded, and loaded again if it is gone back to.
    /// A kept page holds its document and the script engine of its thread, with those of its
    /// frames and workers: about 17 MiB for a small page on Linux
    /// (`docs/measurements/process-split.md`), but about 170 MB for a page of a large site on
    /// Windows, so that 8 of them took more than a gigabyte (issue #2638). The larger figure is
    /// an estimate from one run with two sites in one tab and one process.
    pub session_history_max_kept_pages: i64,
    /// The background color of shell's viewport. This will be used by OpenGL's `glClearColor`.
    pub shell_background_color_rgba: [f64; 4],
    /// <https://storage.spec.whatwg.org/#obtain-a-storage-key>
    pub storage_enabled: bool,
    pub webgl_testing_context_creation_error: bool,
    /// Maximum number of workers for the main thread pool
    pub thread_pool_workers_max: u64,
    /// Number of workers per thread pool, if we fail to detect how much
    /// parallelism is available at runtime.
    pub thread_pool_fallback_workers: u64,
    /// Maximum number of workers for the asynchronous networking runtime thread pool
    pub thread_pool_async_runtime_workers_max: u64,
    /// Number of worker threads used to rasterize a canvas.
    /// This preference currently only affects the vello_cpu backend.
    /// Setting this pref to `0` uses the single-threaded backend and
    /// avoids creating a threadpool.
    /// For small canvas sizes this pref is ignored and no threadpool is created.
    pub thread_pool_canvas_workers: u64,
    /// Maximum number of workers for WebRender
    pub thread_pool_webrender_workers_max: u64,
    /// The user-agent to use for Servo. This can also be set via [`UserAgentPlatform`] in
    /// order to set the value to the default value for the given platform.
    pub user_agent: String,
    /// Whether or not the viewport meta tag is enabled.
    pub viewport_meta_enabled: bool,
    pub log_filter: String,
    /// Whether the accessibility code is enabled.
    pub accessibility_enabled: bool,
    /// Whether to run accessibility tree integrity checks, and any other expensive checks.
    /// This should only be true in tests.
    pub expensive_accessibility_test_assertions_enabled: bool,
    /// Exposes internal JS API functions that are usually restricted to `about:...` pages
    /// Useful if you want to get memory report or force GC in a test page
    pub expose_servointernals_globally: bool,
}

impl Preferences {
    const fn const_default() -> Self {
        Self {
            css_animations_testing_enabled: false,
            editing_caret_blink_time: 600,
            devtools_server_enabled: false,
            devtools_server_listen_address: String::new(),
            devtools_network_response_body_limit: 1024 * 1024, // 1 MB
            dom_adoptedstylesheet_enabled: false,
            dom_allow_preloading_module_descendants: false,
            dom_allow_scripts_to_close_windows: false,
            dom_async_clipboard_enabled: false,
            dom_bluetooth_enabled: false,
            dom_bluetooth_testing_enabled: false,
            dom_canvas_capture_enabled: false,
            dom_canvas_text_enabled: true,
            dom_canvas_backend: String::new(),
            dom_canvas_msg_buffer_size: 16,
            dom_composition_event_enabled: false,
            dom_credential_management_enabled: false,
            dom_crypto_subtle_enabled: true,
            dom_document_dblclick_dist: 1,
            dom_document_dblclick_timeout: 300,
            dom_entries_api_enabled: false,
            dom_exec_command_enabled: false,
            dom_fontface_enabled: false,
            dom_fullscreen_test: false,
            dom_gamepad_enabled: true,
            dom_geolocation_enabled: false,
            dom_geolocation_test_position_enabled: false,
            dom_geolocation_test_accuracy: 0.0,
            dom_geolocation_test_heading: 0.0,
            dom_geolocation_test_latitude: -37.0675,
            dom_geolocation_test_longitude: -12.3111,
            dom_geolocation_test_speed: 0.0,
            dom_wakelock_enabled: false,
            dom_mediasource_enabled: false,
            dom_indexeddb_enabled: false,
            dom_indexeddb_site_limit_bytes: 0,
            dom_indexeddb_total_limit_bytes: 0,
            dom_intersection_observer_enabled: false,
            dom_microdata_testing_enabled: false,
            dom_navigator_protocol_handlers_enabled: false,
            dom_notification_enabled: false,
            dom_parallel_css_parsing_enabled: true,
            dom_offscreen_canvas_enabled: false,
            dom_permissions_enabled: false,
            dom_permissions_testing_allowed_in_nonsecure_contexts: false,
            dom_sanitizer_enabled: false,
            dom_script_asynch: false,
            dom_storage_manager_api_enabled: false,
            dom_serviceworker_enabled: false,
            dom_serviceworker_timeout_seconds: 60,
            dom_sharedworker_enabled: true,
            dom_servo_helpers_enabled: false,
            dom_servoparser_async_html_tokenizer_enabled: false,
            dom_speech_synthesis_enabled: false,
            dom_testbinding_enabled: false,
            dom_testbinding_prefcontrolled2_enabled: false,
            dom_testbinding_prefcontrolled_enabled: false,
            dom_testbinding_preference_value_falsy: false,
            dom_testbinding_preference_value_quote_string_test: String::new(),
            dom_testbinding_preference_value_space_string_test: String::new(),
            dom_testbinding_preference_value_string_empty: String::new(),
            dom_testbinding_preference_value_string_test: String::new(),
            dom_testbinding_preference_value_truthy: false,
            dom_testing_element_activation_enabled: false,
            dom_testing_html_input_element_select_files_enabled: false,
            dom_testing_mediasource_types_enabled: false,
            dom_testperf_enabled: false,
            dom_testutils_enabled: false,
            // Following Firefox and Chrome, we are enabling the touch events legacy APIs for android.
            // Additionally, enabling it in ohos for compatibility as well.
            dom_touch_events_legacy_apis_enabled: cfg!(target_os = "android") |
                cfg!(target_env = "ohos"),
            dom_touch_screen_present: false,
            dom_transient_activation_duration_ms: 5000,
            dom_web_animations_enabled: false,
            dom_webassembly_boa_enabled: true,
            dom_webgl2_enabled: false,
            dom_webgpu_enabled: false,
            dom_webgpu_wgpu_backend: String::new(),
            dom_webrtc_enabled: false,
            dom_webrtc_transceiver_enabled: false,
            dom_webxr_enabled: true,
            dom_webxr_first_person_observer_view: false,
            dom_webxr_glwindow_cubemap: false,
            dom_webxr_glwindow_enabled: true,
            dom_webxr_glwindow_left_right: false,
            dom_webxr_glwindow_red_cyan: false,
            dom_webxr_glwindow_spherical: false,
            dom_webxr_hands_enabled: true,
            dom_webxr_layers_enabled: false,
            dom_webxr_openxr_enabled: true,
            dom_webxr_sessionavailable: false,
            dom_webxr_test: false,
            dom_webxr_unsafe_assume_user_intent: false,
            dom_worklet_blockingsleep_enabled: false,
            dom_worklet_enabled: false,
            dom_worklet_testing_enabled: false,
            dom_worklet_timeout_ms: 10,
            dom_visual_viewport_enabled: true,
            accessibility_enabled: false,
            expensive_accessibility_test_assertions_enabled: false,
            fonts_default: String::new(),
            fonts_default_monospace_size: 13,
            fonts_default_size: 16,
            fonts_monospace: String::new(),
            fonts_sans_serif: String::new(),
            fonts_serif: String::new(),
            gfx_precache_shaders: false,
            gfx_scroll_bars_enabled: false,
            gfx_text_antialiasing_enabled: true,
            gfx_subpixel_text_antialiasing_enabled: true,
            gfx_texture_swizzling_enabled: true,
            image_hidden_release_delay_ms: 30_000,
            image_key_batch_size: 10,
            inspector_show_servo_internal_shadow_roots: false,
            input_event_script_wait_ms: 400,
            input_wheel_layout_wait_ms: 100,
            intl_locale_override: String::new(),
            js_asmjs_enabled: true,
            js_baseline_interpreter_enabled: true,
            js_baseline_jit_enabled: true,
            js_baseline_jit_unsafe_eager_compilation_enabled: false,
            js_disable_jit: false,
            js_ion_enabled: true,
            js_ion_unsafe_eager_compilation_enabled: false,
            js_kept_scripts_front_mib: 96,
            js_kept_scripts_idle_seconds: 300,
            js_kept_scripts_look_seconds: 30,
            js_kept_scripts_short_memory_percent: 10,
            // The layout system currently does not work with compacting GC, so it is disabled by default.
            // See https://github.com/servo/servo/issues/47577
            js_mem_gc_compacting_enabled: false,
            js_mem_gc_empty_chunk_count_min: 1,
            js_mem_gc_high_frequency_heap_growth_max: 300,
            js_mem_gc_high_frequency_heap_growth_min: 150,
            js_mem_gc_high_frequency_high_limit_mb: 500,
            js_mem_gc_high_frequency_low_limit_mb: 100,
            js_mem_gc_high_frequency_time_limit_ms: 1000,
            js_mem_gc_hidden_delay_ms: 60_000,
            js_mem_gc_incremental_enabled: false,
            js_mem_gc_incremental_slice_ms: 10,
            js_mem_gc_low_frequency_heap_growth: 150,
            js_mem_gc_malloc_threshold_base_mb: 38,
            js_mem_gc_per_zone_enabled: false,
            js_mem_gc_urgent_threshold_mb: 16,
            js_mem_gc_zeal_frequency: 100,
            js_mem_gc_zeal_level: 0,
            js_mem_max: -1,
            js_native_regex_enabled: true,
            js_panicked_runtimes_left_max: 8,
            js_offthread_compilation_enabled: true,
            js_timers_minimum_duration: 1000,
            js_wasm_baseline_enabled: true,
            js_wasm_enabled: true,
            js_wasm_ion_enabled: true,
            container_timing_enabled: false,
            largest_contentful_paint_enabled: false,
            layout_animations_test_enabled: false,
            layout_css_anchor_positioning_enabled: false,
            layout_css_aspect_ratio_enabled: true,
            layout_css_backdrop_filter_enabled: false,
            layout_css_columns_enabled: false,
            layout_css_container_queries_enabled: true,
            layout_css_ellipse_corners_enabled: false,
            layout_css_font_variations_enabled: true,
            layout_css_has_selector_enabled: true,
            layout_css_masking_enabled: true,
            layout_css_scroll_behavior_enabled: true,
            layout_css_text_overflow_enabled: true,
            layout_css_word_break_break_word_enabled: true,
            layout_css_webkit_text_fill_color_enabled: true,
            layout_css_writing_mode_enabled: false,
            layout_display_list_interest_area: String::new(),
            layout_display_list_held_bar_max_bytes: 64 * 1024 * 1024,
            layout_prefers_reduced_motion: false,
            layout_scroll_glide_enabled: true,
            layout_style_sharing_cache_enabled: true,
            // TODO(mrobinson): This should likely be based on the number of processors.
            layout_threads: 3,
            layout_parallelism_job_count_minimum: 4,
            layout_parallelism_job_size_minimum: 16,
            mathml_core_enabled: false,
            media_glvideo_enabled: false,
            media_process_audio_sink: String::new(),
            media_process_enabled: false,
            media_testing_enabled: false,
            network_apart_enabled: true,
            network_connection_timeout: 15,
            network_cookies_third_party_blocked: true,
            network_cookies_third_party_allowed_sites: Vec::new(),
            // As Firefox's `network.http.response.timeout`.
            network_request_body_timeout: 300,
            network_enforce_tls_enabled: false,
            network_enforce_tls_localhost: false,
            network_enforce_tls_onion: false,
            network_http_cache_enabled: true,
            network_http_disk_cache_enabled: false,
            network_http_disk_cache_size: 1024 * 1024 * 100, // Roughly 100MB
            network_proxy_mode: String::new(),
            network_proxy_url: String::new(),
            network_proxy_bypass: String::new(),
            network_http_cache_size: 5000,
            network_local_directory_listing_enabled: true,
            network_use_webpki_roots: false,
            network_keepalive_time_after_page_ms: 30_000,
            network_max_content_length: 5 * 1024 * 1024,
            perf_thread_boost_enabled: true,
            session_history_max_length: 20,
            session_history_max_entries: 50,
            session_history_max_kept_pages: 3,
            shell_background_color_rgba: [1.0, 1.0, 1.0, 1.0],
            storage_enabled: true,
            log_filter: String::new(),
            thread_pool_workers_max: 4,
            thread_pool_async_runtime_workers_max: 6,
            thread_pool_fallback_workers: 3,
            // <https://github.com/linebender/vello/blob/c95b228e1cf73bf96338e8c8ae0d145553f8f99c/sparse_strips/vello_cpu/examples/basic.rs#L51>
            // According to this example 2-4 give the best results.
            thread_pool_canvas_workers: 3,
            thread_pool_webrender_workers_max: 4,
            webgl_testing_context_creation_error: false,
            user_agent: String::new(),
            viewport_meta_enabled: false,
            expose_servointernals_globally: false,
            embedder_name: String::new(),
        }
    }

    /// The preferences that a content process is given (issue #94, gap G13 of
    /// `docs/design/process-split.md`, `docs/design/process-other-files.md`): those whose names
    /// are on the written list [`CONTENT_PROCESS_PREFIXES`] and [`CONTENT_PROCESS_NAMES`]. Every
    /// other preference has its built-in default in the copy, so a content process does not learn
    /// the first process's proxy (which may carry a password), the address its developer tools
    /// listen on, or the size of its caches. The defaults do not read the environment.
    pub fn for_content_process(&self) -> Self {
        let mut given = Self::const_default();
        for name in Self::all_fields() {
            if Self::is_given_to_content_processes(name) {
                given.set_value(name, self.get_value(name));
            }
        }
        given
    }

    /// Whether a content process is given the preference with this name. A new preference is
    /// given only if its name starts with one of the prefixes (the groups that script, layout and
    /// the other crates of a content process read), so one that is not on the list is withheld
    /// until somebody adds it, and the test that holds the list says so.
    pub fn is_given_to_content_processes(name: &str) -> bool {
        CONTENT_PROCESS_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix)) ||
            CONTENT_PROCESS_NAMES.contains(&name)
    }

    /// The amount of time that a half cycle of a text caret blink takes. If blinking is disabled
    /// this returns `None`.
    pub fn editing_caret_blink_time(&self) -> Option<Duration> {
        if self.editing_caret_blink_time > 0 {
            Some(Duration::from_millis(self.editing_caret_blink_time))
        } else {
            None
        }
    }
}

impl Default for Preferences {
    fn default() -> Self {
        let mut preferences = Self::const_default();
        preferences.user_agent = UserAgentPlatform::default().to_user_agent_string();
        preferences.network_proxy_mode = "system".into();
        preferences.embedder_name = "unknown-servo-embedder".into();

        preferences
    }
}

pub enum UserAgentPlatform {
    Desktop,
    Android,
    OpenHarmony,
    Ios,
}

impl UserAgentPlatform {
    /// Return the default `UserAgentPlatform` for this platform. This is
    /// not an implementation of `Default` so that it can be `const`.
    pub const fn default() -> Self {
        if cfg!(target_os = "android") {
            Self::Android
        } else if cfg!(target_env = "ohos") {
            Self::OpenHarmony
        } else if cfg!(target_os = "ios") {
            Self::Ios
        } else {
            Self::Desktop
        }
    }
}

impl UserAgentPlatform {
    /// Convert this [`UserAgentPlatform`] into its corresponding `String` value, ie the
    /// default user-agent to use for this platform.
    ///
    /// This is the one place that builds the user agent (issue #220,
    /// `docs/design/user-agent.md`). Its inputs are the system and the version, and
    /// nothing else: not the protection mode, not the person, not the site. Everybody
    /// who runs one version on one system sends the same string.
    pub fn to_user_agent_string(&self) -> String {
        user_agent_string(
            &self.system_token(),
            env!("CARGO_PKG_VERSION"),
            FIREFOX_COMPATIBILITY_VERSION,
        )
    }

    /// What the user agent says about the system. It is as coarse as the systems
    /// allow: the family and the kind of processor, and no version of the system
    /// that is finer than the one that the family has frozen.
    fn system_token(&self) -> String {
        match self {
            UserAgentPlatform::Desktop
                if cfg!(all(target_os = "windows", target_arch = "x86_64")) =>
            {
                format!("Windows NT 10.0; Win64; {ARCH}")
            },
            UserAgentPlatform::Desktop if cfg!(target_os = "macos") => {
                "Macintosh; Intel Mac OS X 10.15".to_owned()
            },
            UserAgentPlatform::Desktop => format!("X11; Linux {ARCH}"),
            UserAgentPlatform::Android => "Android 10; Mobile".to_owned(),
            UserAgentPlatform::OpenHarmony => "OpenHarmony; Mobile".to_owned(),
            UserAgentPlatform::Ios => "iPhone; CPU iPhone OS 18_6 like Mac OS X".to_owned(),
        }
    }
}

/// The name that the browser gives itself to sites, in the user agent (issue #220).
///
/// The product has no name yet, so this is a neutral placeholder. It is the one place
/// that holds the name: replace this constant and nothing else, and the tests below
/// follow it. It must be a single token of the characters that HTTP allows in a
/// product name (letters, digits, `-`, `.` and `_`), with no `/` and no space.
pub const PRODUCT_TOKEN: &str = "UnnamedBrowser";

/// The version of Firefox that the user agent names as a compatibility token, or
/// `None` for a user agent that names no other browser.
///
/// Servo is not Firefox, and the user agent says so by naming the engine and the
/// product. The token stays, with the version that the sites were measured against,
/// because some of the target sites refuse or simplify their pages for a browser they
/// do not know (Google's home pages, and the bot walls of Kohl's, NBA and Expedia, in the
/// measurement of `docs/design/user-agent.md`). When the sites know the product, set this
/// to `None`, run the measurement of the note again, and the user agent names only what
/// it is. The version is kept at a recent release of Firefox and moves with it.
pub const FIREFOX_COMPATIBILITY_VERSION: Option<&str> = Some("153.0");

/// The second compatibility token (issue #658): some servers, Microsoft's among them,
/// refuse a string that names Firefox without it. The date is the frozen one that
/// Firefox sends, and the one that `navigator.productSub` gives.
const GECKO_COMPATIBILITY_TOKEN: &str = "Gecko/20100101";

/// The user agent for a system and a version, in one of two forms.
///
/// With a compatibility version:
/// `Mozilla/5.0 (SYSTEM; rv:F) Gecko/20100101 Servo/V PRODUCT/V Firefox/F`.
/// `Gecko/20100101` is a claim of compatibility and nothing else: the engine is not
/// Gecko. It goes with the Firefox token, and is left out with it.
/// Without: `Mozilla/5.0 (SYSTEM) Servo/V PRODUCT/V`. `Mozilla/5.0` and the system are
/// what every browser sends and what sites that read the string for the system look for;
/// `Servo/V` and `PRODUCT/V` are the engine and the product, each with its version.
fn user_agent_string(system: &str, version: &str, firefox_compatibility: Option<&str>) -> String {
    let own = format!("Servo/{version} {PRODUCT_TOKEN}/{version}");
    match firefox_compatibility {
        Some(firefox) => format!(
            "Mozilla/5.0 ({system}; rv:{firefox}) {GECKO_COMPATIBILITY_TOKEN} {own} Firefox/{firefox}"
        ),
        None => format!("Mozilla/5.0 ({system}) {own}"),
    }
}

#[cfg(test)]
mod user_agent_tests {
    use super::*;

    const VERSION: &str = env!("CARGO_PKG_VERSION");

    /// Every platform, so that the tests do not depend on the system that they run on
    /// (the desktop's token is that of the system the test runs on).
    fn every_platform() -> [UserAgentPlatform; 4] {
        [
            UserAgentPlatform::Desktop,
            UserAgentPlatform::Android,
            UserAgentPlatform::OpenHarmony,
            UserAgentPlatform::Ios,
        ]
    }

    #[test]
    fn the_user_agent_names_the_engine_and_the_product() {
        for platform in every_platform() {
            let user_agent = platform.to_user_agent_string();
            let system = platform.system_token();
            let own = format!("Servo/{VERSION} {PRODUCT_TOKEN}/{VERSION}");
            assert!(user_agent.starts_with(&format!("Mozilla/5.0 ({system}")));
            assert!(user_agent.contains(&format!(" {own}")), "{user_agent:?}");
            assert_eq!(user_agent.matches(PRODUCT_TOKEN).count(), 1);
            assert_eq!(user_agent.matches("Servo/").count(), 1);
        }
    }

    #[test]
    fn the_shipped_user_agent_has_the_form_that_was_measured() {
        // The form of docs/design/user-agent.md, section 9, mode `compatgecko`.
        for platform in every_platform() {
            let system = platform.system_token();
            let firefox = FIREFOX_COMPATIBILITY_VERSION.expect("the measured form has the token");
            assert_eq!(
                platform.to_user_agent_string(),
                format!(
                    "Mozilla/5.0 ({system}; rv:{firefox}) Gecko/20100101 Servo/{VERSION} {PRODUCT_TOKEN}/{VERSION} Firefox/{firefox}"
                )
            );
        }
    }

    #[test]
    fn the_only_other_names_are_the_two_compatibility_tokens() {
        for platform in every_platform() {
            let user_agent = platform.to_user_agent_string();
            for other in ["Chrome", "Safari", "AppleWebKit"] {
                assert!(!user_agent.contains(other), "{user_agent:?} names {other}");
            }
            for claimed in ["Firefox", "Gecko"] {
                assert_eq!(
                    user_agent.matches(claimed).count(),
                    usize::from(FIREFOX_COMPATIBILITY_VERSION.is_some()),
                    "{user_agent:?}"
                );
            }
        }
    }

    #[test]
    fn without_the_compatibility_token_it_names_no_other_browser_at_all() {
        for platform in every_platform() {
            let system = platform.system_token();
            let user_agent = user_agent_string(&system, VERSION, None);
            assert_eq!(
                user_agent,
                format!("Mozilla/5.0 ({system}) Servo/{VERSION} {PRODUCT_TOKEN}/{VERSION}")
            );
            for other in ["Firefox", "Gecko", "rv:", "Chrome", "Safari"] {
                assert!(!user_agent.contains(other), "{user_agent:?} names {other}");
            }
        }
    }

    #[test]
    fn the_compatibility_version_is_the_same_in_both_places_that_say_it() {
        if let Some(firefox) = FIREFOX_COMPATIBILITY_VERSION {
            // Major and minor, as Firefox writes it in its own string.
            let (major, minor) = firefox.split_once('.').expect("MAJOR.MINOR");
            assert!(major.parse::<u32>().is_ok() && minor.parse::<u32>().is_ok());
            let user_agent = user_agent_string("X11; Linux x86_64", VERSION, Some(firefox));
            assert!(user_agent.contains(&format!("; rv:{firefox})")));
            assert!(user_agent.ends_with(&format!(" Firefox/{firefox}")));
        }
    }

    #[test]
    fn the_product_token_is_one_token() {
        assert!(!PRODUCT_TOKEN.is_empty());
        assert!(
            PRODUCT_TOKEN
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')),
            "{PRODUCT_TOKEN:?} must be one HTTP product name"
        );
    }

    #[test]
    fn the_string_is_a_valid_header_value() {
        for platform in every_platform() {
            for compatibility in [FIREFOX_COMPATIBILITY_VERSION, None] {
                let user_agent =
                    user_agent_string(&platform.system_token(), VERSION, compatibility);
                // Printable ASCII, no line break.
                assert!(user_agent.bytes().all(|b| (0x20..0x7f).contains(&b)));
            }
        }
    }

    #[test]
    fn the_default_user_agent_is_the_same_everywhere_it_is_read() {
        // The preference that the net code and `navigator.userAgent` read, and the
        // address `servo:default-user-agent`, all come from this one function, and it
        // has no input that could make two people's strings differ: no mode, no
        // profile, no site, no time.
        let platform = UserAgentPlatform::default();
        assert_eq!(
            Preferences::default().user_agent,
            platform.to_user_agent_string()
        );
        assert_eq!(
            platform.to_user_agent_string(),
            UserAgentPlatform::default().to_user_agent_string()
        );
    }
}

#[cfg(test)]
mod content_process_tests {
    use super::*;

    /// The written list of the document, which this test holds the code to (issue #94). Read when
    /// the test runs, so that editing the document does not make the crate build again.
    fn document() -> String {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/design/process-other-files.md"
        );
        std::fs::read_to_string(path).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
    }

    fn withheld() -> Vec<&'static str> {
        Preferences::all_fields()
            .into_iter()
            .filter(|name| !Preferences::is_given_to_content_processes(name))
            .collect()
    }

    #[test]
    fn a_content_process_is_not_given_the_proxy_or_the_caches() {
        let mut first = Preferences::default();
        first.network_proxy_mode = "manual".into();
        first.network_proxy_url = "http://user:password@proxy.example:3128".into();
        first.network_proxy_bypass = "internal.example".into();
        first.network_http_cache_size = 1;
        first.network_http_disk_cache_size = 2;
        first.devtools_server_listen_address = "0.0.0.0:6080".into();
        first.embedder_name = "a browser".into();
        first.log_filter = "trace".into();
        first.dom_bluetooth_enabled = true;
        first.user_agent = "A user agent".into();
        first.thread_pool_workers_max = 9;

        let given = first.for_content_process();
        let text = serde_json::to_string(&given).unwrap();
        assert!(
            !text.contains("password") && !text.contains("proxy.example") && !text.contains("6080"),
            "{text}"
        );
        assert_eq!(Preferences::default().network_proxy_mode, "system");
        let built_in = Preferences::const_default();
        assert_eq!(given.network_proxy_url, built_in.network_proxy_url);
        assert_eq!(
            given.network_http_cache_size,
            built_in.network_http_cache_size
        );
        assert_eq!(
            given.network_http_disk_cache_size,
            built_in.network_http_disk_cache_size
        );
        assert_eq!(given.embedder_name, built_in.embedder_name);
        assert_eq!(given.log_filter, built_in.log_filter);
        // What a content process reads is given.
        assert!(given.dom_bluetooth_enabled);
        assert_eq!(given.user_agent, "A user agent");
        assert_eq!(given.thread_pool_workers_max, 9);
    }

    #[test]
    fn every_preference_is_either_given_whole_or_has_its_built_in_value() {
        let mut first = Preferences::default();
        // A value that differs from the default in every preference that can be turned.
        for name in Preferences::all_fields() {
            let changed = match first.get_value(name) {
                PrefValue::Bool(value) => PrefValue::Bool(!value),
                PrefValue::Str(value) => PrefValue::Str(format!("{value} changed")),
                PrefValue::Int(value) => PrefValue::Int(value.saturating_add(1)),
                PrefValue::UInt(value) => PrefValue::UInt(value.saturating_add(1)),
                PrefValue::Float(value) => PrefValue::Float(value + 1.0),
                other => other,
            };
            first.set_value(name, changed);
        }
        let given = first.for_content_process();
        let built_in = Preferences::const_default();
        for name in Preferences::all_fields() {
            let expected = if Preferences::is_given_to_content_processes(name) {
                first.get_value(name)
            } else {
                built_in.get_value(name)
            };
            assert_eq!(given.get_value(name), expected, "{name}");
        }
    }

    #[test]
    fn the_preferences_that_a_content_process_reads_are_given() {
        // Each of these is read by script, layout, the fonts or the profilers' reporters in a
        // content process; the list was found by searching their source for each name.
        for name in [
            "dom_webgpu_enabled",
            "image_hidden_release_delay_ms",
            "js_ion_enabled",
            "layout_threads",
            "layout_css_columns_enabled",
            "fonts_default",
            "media_testing_enabled",
            "devtools_server_enabled",
            "shell_background_color_rgba",
            "storage_enabled",
            "user_agent",
            "viewport_meta_enabled",
            "thread_pool_workers_max",
            "thread_pool_canvas_workers",
            "perf_thread_boost_enabled",
            "accessibility_enabled",
        ] {
            assert!(Preferences::exists(name), "{name} is not a preference");
            assert!(Preferences::is_given_to_content_processes(name), "{name}");
        }
    }

    #[test]
    fn the_preferences_that_are_withheld_are_the_ones_the_document_lists() {
        let withheld = withheld();
        let document = document();
        assert!(
            withheld.contains(&"network_proxy_url") &&
                withheld.contains(&"network_proxy_bypass") &&
                withheld.contains(&"devtools_server_listen_address"),
            "{withheld:?}"
        );
        for name in &withheld {
            assert!(
                document.contains(&format!("`{name}`")),
                "the preference {name} is withheld from content processes and \
                 docs/design/process-other-files.md does not say so"
            );
        }
        for prefix in CONTENT_PROCESS_PREFIXES {
            assert!(
                document.contains(&format!("`{prefix}*`")),
                "the group {prefix}* is given to content processes and the document does not say so"
            );
        }
        for name in CONTENT_PROCESS_NAMES {
            assert!(Preferences::exists(name), "{name} is not a preference");
            assert!(
                document.contains(&format!("`{name}`")),
                "the preference {name} is given to content processes and the document does not say so"
            );
        }
    }
}
